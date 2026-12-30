//! Draws every page on a canvas that writes SVG: each one in both languages, at the smallest and
//! the usual size, must keep its texts and its controls inside the window. `SETTINGS_SHEET=<dir>`
//! keeps the drawings, to look at a page without a Windows machine (`wallpaper.jpg` in that
//! folder stands for the desktop).

use render::kit::Rgba;
use render::style::{Document, Material, Part, Style};
use settings::canvas::{Canvas, Font, Image, Wall};
use settings::glass::Under;
use settings::layout::{MIN_H, MIN_W, Rect, START_H, START_W};
use settings::options::{LANGUAGE, ROWS};
use settings::update::{Step as Work, Update};
use settings::view::{Action, Chrome, Ground, Model, Page, Rehearsal, Scene, Step};
use std::cell::{Cell, RefCell};
use std::fmt::Write;

#[derive(Default)]
struct Svg {
    body: RefCell<String>,
    ids: Cell<u32>,
    /// Texts wider than the box they were given.
    cut: RefCell<Vec<String>>,
}

fn paint(c: Rgba) -> String {
    let [r, g, b] = [c[0], c[1], c[2]].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    format!("rgb({r},{g},{b})")
}

fn shape(r: Rect, radius: f32) -> String {
    format!(r#"x="{:.2}" y="{:.2}" width="{:.2}" height="{:.2}" rx="{radius:.2}""#, r.x, r.y, r.w.max(0.0), r.h.max(0.0))
}

impl Svg {
    fn id(&self) -> u32 {
        self.ids.set(self.ids.get() + 1);
        self.ids.get()
    }
    fn put(&self, s: String) {
        let _ = writeln!(self.body.borrow_mut(), "{s}");
    }
    fn ramp(&self, r: Rect, top: Rgba, bottom: Rgba) -> u32 {
        let id = self.id();
        self.put(format!(
            r#"<linearGradient id="g{id}" gradientUnits="userSpaceOnUse" x1="0" x2="0" y1="{}" y2="{}"><stop offset="0" stop-color="{}" stop-opacity="{}"/><stop offset="1" stop-color="{}" stop-opacity="{}"/></linearGradient>"#,
            r.y, r.bottom(), paint(top), top[3], paint(bottom), bottom[3]
        ));
        id
    }
}

fn look(font: Font) -> (f32, &'static str, &'static str) {
    match font {
        Font::Body => (14.0, "400", "start"),
        Font::Middle => (14.0, "400", "middle"),
        Font::Trailing => (14.0, "400", "end"),
        Font::Small => (12.0, "400", "start"),
        Font::Strong => (14.0, "600", "start"),
        Font::Title => (22.0, "600", "start"),
        Font::Key => (20.0, "600", "middle"),
        Font::Glyph => (16.0, "400", "middle"),
        Font::Chrome => (10.0, "400", "middle"),
    }
}

/// Close to Segoe UI's widths.
fn measured(text: &str, font: Font) -> f32 {
    let em: f32 = text
        .chars()
        .map(|c| match c {
            'i' | 'l' | 'j' | '.' | ',' | ':' | '’' | '\'' | ' ' | 'I' | '!' => 0.26,
            't' | 'f' | 'r' | '-' => 0.36,
            'm' | 'w' | 'M' | 'W' => 0.86,
            c if c.is_uppercase() => 0.64,
            _ => 0.54,
        })
        .sum();
    em * look(font).0
}

impl Canvas for Svg {
    fn fill(&self, r: Rect, radius: f32, c: Rgba) {
        if c[3] > 0.0 {
            self.put(format!(r#"<rect {} fill="{}" fill-opacity="{:.3}"/>"#, shape(r, radius), paint(c), c[3]));
        }
    }
    fn gradient(&self, r: Rect, radius: f32, top: Rgba, bottom: Rgba) {
        let id = self.ramp(r, top, bottom);
        self.put(format!(r#"<rect {} fill="url(#g{id})"/>"#, shape(r, radius)));
    }
    fn edge(&self, r: Rect, radius: f32, width: f32, top: Rgba, bottom: Rgba) {
        let id = self.ramp(r, top, bottom);
        self.put(format!(r#"<rect {} fill="none" stroke="url(#g{id})" stroke-width="{width}"/>"#, shape(r.inset(width / 2.0), radius - width / 2.0)));
    }
    fn shadow(&self, r: Rect) {
        let id = self.id();
        let (x, y, x1, y1) = (r.x, r.y, r.right(), r.bottom());
        self.put(format!(
            r##"<clipPath id="s{id}"><path clip-rule="evenodd" d="M{} {}H{}V{}H{}ZM{x} {}Q{x} {y} {} {y}H{}Q{x1} {y} {x1} {}V{}Q{x1} {y1} {} {y1}H{}Q{x} {y1} {x} {}Z"/></clipPath><g clip-path="url(#s{id})"><rect {} fill="#000" fill-opacity=".42" filter="url(#soft)"/></g>"##,
            x - 60.0, y - 60.0, x1 + 60.0, y1 + 60.0, x - 60.0, y + 14.0, x + 14.0, x1 - 14.0, y + 14.0, y1 - 14.0, x1 - 14.0, x + 14.0, y1 - 14.0,
            shape(r.shifted(0.0, 8.0), 14.0)
        ));
    }
    fn label(&self, text: &str, font: Font, r: Rect, c: Rgba) {
        let (size, weight, anchor) = look(font);
        let icon = matches!(font, Font::Glyph | Font::Chrome);
        if !icon && measured(text, font) > r.w + 1.0 {
            self.cut.borrow_mut().push(format!("'{text}' {:.0} in {:.0}", measured(text, font), r.w));
        }
        let x = match anchor {
            "start" => r.x,
            "middle" => r.x + r.w / 2.0,
            _ => r.right(),
        };
        let family = if icon { "Icons" } else { "Selawik" };
        self.put(format!(
            r#"<text x="{x:.2}" y="{:.2}" font-family="{family}" font-size="{size}" font-weight="{weight}" text-anchor="{anchor}" dominant-baseline="central" fill="{}" fill-opacity="{:.3}">{}</text>"#,
            r.y + r.h / 2.0, paint(c), c[3], text.replace('&', "&amp;")
        ));
    }
    fn width(&self, text: &str, font: Font) -> f32 {
        measured(text, font)
    }
    fn image(&self, image: Image, r: Rect) -> bool {
        let color = match image {
            Image::Logo => {
                self.put(format!(r#"<image href="explorust.svg" x="{}" y="{}" width="{}" height="{}"/>"#, r.x, r.y, r.w, r.h));
                return true;
            }
            Image::App(i) => ["#f5c451", "#3f8cff", "#23b28a", "#e4572e", "#8b6cf0", "#f08fb0", "#4cc2ff"][i % 7],
        };
        self.put(format!(r#"<rect {} fill="{color}"/>"#, shape(r, r.w * 0.22)));
        true
    }
    fn icons(&self) -> usize {
        15
    }
    fn wall(&self, wall: Wall, r: Rect, radius: f32, area: Rect, opacity: f32) -> bool {
        let id = self.id();
        let filter = match wall {
            Wall::Sharp => "",
            Wall::Blurred => r#" filter="url(#blur)""#,
            Wall::Hue => r#" filter="url(#hue)""#,
        };
        // Drawn wider than its area: a blurred edge must not show.
        let out = area.inset(if filter.is_empty() { 0.0 } else { -30.0 });
        self.put(format!(
            r#"<clipPath id="c{id}"><rect {}/></clipPath><g clip-path="url(#c{id})" opacity="{opacity}"><image href="wallpaper.jpg" x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="xMidYMax slice"{filter}/></g>"#,
            shape(r, radius), out.x, out.y, out.w, out.h
        ));
        true
    }
    fn push(&self, r: Rect, radius: f32, opacity: f32) {
        let id = self.id();
        self.put(format!(r#"<clipPath id="c{id}"><rect {}/></clipPath><g clip-path="url(#c{id})" opacity="{opacity:.3}">"#, shape(r, radius)));
    }
    fn pop(&self) {
        self.put("</g>".into());
    }
    fn scale(&self, k: f32, x: f32, y: f32) {
        self.put(if k == 1.0 && x == 0.0 && y == 0.0 { "</g>".into() } else { format!(r#"<g transform="translate({x:.2} {y:.2}) scale({k:.4})">"#) });
    }
}

fn model(page: Page, fr: bool) -> Model {
    let mut doc = Document::default();
    doc.set(Part::Taskbar, Style { material: Material::Acrylic, opacity: 20 });
    Model {
        doc,
        page,
        hovered: None,
        pressed: None,
        focused: None,
        keyboard: false,
        scroll: 0.0,
        values: vec![None; ROWS as usize],
        fr,
        error: false,
        undo: None,
        accent: (0x8B, 0x5C, 0xF6),
        light: false,
        zoomed: false,
        update: Update::Current(env!("CARGO_PKG_VERSION").into()),
        rehearsal: Rehearsal::None,
        held: [false; 4],
        clock: ("14:32".into(), "30/12/2026".into()),
    }
}

fn draw(name: &str, m: &Model, (w, h): (f32, f32), under: Under) -> settings::view::Frame {
    let (scene, svg) = (Scene::default(), Svg::default());
    // The second frame, once everything is at its target.
    let g = Ground { w, h, under, dt: 1.0 / 60.0, animate: false };
    scene.draw(&svg, m, g);
    svg.body.borrow_mut().clear();
    svg.cut.borrow_mut().clear();
    let frame = scene.draw(&svg, m, g);
    assert!(!frame.moving, "{name}: a page at rest asks for another frame");
    assert_eq!(*svg.cut.borrow(), Vec::<String>::new(), "{name}: a text is cut");
    if let Ok(dir) = std::env::var("SETTINGS_SHEET") {
        // What Windows' acrylic makes of the desktop behind the window.
        let behind = r#"<image href="wallpaper.jpg" width="100%" height="100%" preserveAspectRatio="xMidYMid slice" filter="url(#blur)"/><rect width="100%" height="100%" fill="rgb(44,44,44)" fill-opacity=".45"/>"#;
        let text = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}"><defs><filter id="blur"><feGaussianBlur stdDeviation="26"/></filter><filter id="hue"><feGaussianBlur stdDeviation="80"/></filter><filter id="soft" x="-40%" y="-40%" width="180%" height="180%"><feGaussianBlur stdDeviation="12"/></filter></defs>{behind}{}</svg>"#,
            svg.body.borrow()
        );
        std::fs::write(std::path::Path::new(&dir).join(format!("{name}.svg")), text).unwrap();
    }
    frame
}

const SMALL: (f32, f32) = (MIN_W - 16.0, MIN_H - 8.0);
const USUAL: (f32, f32) = (START_W - 16.0, START_H - 8.0);

fn pages() -> Vec<Page> {
    Page::ALL.into_iter().chain(Step::ALL.map(Page::Welcome)).collect()
}

#[test]
fn every_page_keeps_its_texts_and_controls_inside_the_window() {
    for (i, page) in pages().into_iter().enumerate() {
        for (fr, lang) in [(false, "en"), (true, "fr")] {
            for (size, name) in [(SMALL, "small"), (USUAL, "usual")] {
                let mut m = model(page, fr);
                if page == Page::Welcome(Step::Keys) {
                    m.rehearsal = Rehearsal::Open;
                }
                let frame = draw(&format!("{i}-{lang}-{name}"), &m, size, Under::Backdrop);
                assert!(frame.hits.len() > 4);
                for hit in &frame.hits {
                    let inside = hit.rect.x >= 0.0 && hit.rect.right() <= size.0 + 0.01 && hit.rect.y >= 0.0;
                    assert!(inside, "{i} {lang} {name}: {:?} at {:?}", hit.action, hit.rect);
                }
                for button in [Chrome::Minimize, Chrome::Maximize, Chrome::Close] {
                    assert!(frame.hits.iter().any(|h| h.action == Action::Chrome(button)), "every page can be closed");
                }
            }
        }
    }
}

#[test]
fn the_page_of_explorust_offers_the_three_languages() {
    for fr in [false, true] {
        let frame = draw(&format!("language-{fr}"), &model(Page::Explorust, fr), USUAL, Under::Backdrop);
        let offered = |i| frame.hits.iter().any(|h| h.action == Action::Pick(LANGUAGE, i));
        assert!((0..3).all(offered) && !offered(3));
        // Not on the page of the taskbar, whose rows are Windows' own.
        let frame = draw("taskbar", &model(Page::Surface(Part::Taskbar), fr), USUAL, Under::Backdrop);
        assert!(!frame.hits.iter().any(|h| matches!(h.action, Action::Pick(LANGUAGE, _))));
    }
}

#[test]
fn every_state_of_the_update_and_of_the_rehearsal_fits() {
    let v = || "0.12.15".to_string();
    let states = [
        ("checking", Update::Checking),
        ("available", Update::Available { version: v(), size: 14_100_000 }),
        ("working", Update::Working { version: v(), step: Work::Downloading, done: 0.43 }),
        ("installing", Update::Working { version: v(), step: Work::Installing, done: 0.9 }),
        ("updated", Update::Updated(v())),
        ("cancelled", Update::Cancelled(v())),
        ("failed", Update::Failed(Some("Sign in with an administrator account to update".into()))),
        ("offline", Update::Failed(None)),
    ];
    for fr in [false, true] {
        for (name, update) in states.clone() {
            let waits = matches!(update, Update::Available { .. } | Update::Cancelled(_));
            let mut m = model(Page::Explorust, fr);
            m.update = update;
            m.hovered = Some(Action::Update);
            let frame = draw(&format!("update-{name}-{fr}"), &m, SMALL, Under::Backdrop);
            assert_eq!(frame.hits.iter().any(|h| h.action == Action::Update), waits, "{name}");
        }
        for (name, rehearsal) in [("ready", Rehearsal::Ready), ("open", Rehearsal::Open), ("heard", Rehearsal::Heard)] {
            let mut m = model(Page::Welcome(Step::Keys), fr);
            m.rehearsal = rehearsal;
            m.held = [true, true, false, false];
            let frame = draw(&format!("keys-{name}-{fr}"), &m, USUAL, Under::Backdrop);
            assert_eq!(frame.hits.iter().any(|h| h.action == Action::Rehearse), rehearsal == Rehearsal::Ready);
        }
    }
}

#[test]
fn the_window_is_whole_without_windows_glass() {
    let mut m = model(Page::Surface(Part::Taskbar), true);
    m.hovered = Some(Action::Material(Part::Taskbar, Material::Mica));
    draw("no-backdrop", &m, USUAL, Under::Picture([0.125, 0.125, 0.125, 1.0]));
    m.keyboard = true;
    m.focused = Some(Action::Switch(1));
    draw("high-contrast", &m, USUAL, Under::Plain([0.0, 0.0, 0.0, 1.0]));
}
