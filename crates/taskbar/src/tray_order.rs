//! The stored order of the notification icons, `HKCU\Software\explorust\NotificationArea`: the bar
//! order, the flyout order and a promotion in flight in one versioned value (`Orders`), so one
//! registry write stores a drop's orders whole. The value ends with an end marker, so a value cut
//! anywhere is told from a whole one. Builds before it wrote two values, `Order` and
//! `OverflowOrder`, read back when `Orders` is missing or unreadable. Pure logic, tested on any OS.

use crate::tray_drop::{SESSION, persisted};

/// Name of the value.
pub const VALUE: &str = "Orders";
const HEADER: &str = "explorust tray orders 1";
const BAR: &str = "[bar]";
const OVERFLOW: &str = "[overflow]";
const PENDING: &str = "[pending]";
const END: &str = "[end]";

/// What `Orders` holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Orders {
    pub bar: Vec<String>,
    pub overflow: Vec<String>,
    /// A cross-area drop whose promotion (`IsPromoted`, a separate write) may not be stored yet:
    /// the icon's key and its promotion, applied on the next start (`tray_commit::resume`).
    pub pending: Option<(String, bool)>,
}

/// The value's text; session-only keys are left out.
pub fn encode(orders: &Orders) -> String {
    let mut lines = vec![HEADER.to_owned(), BAR.to_owned()];
    lines.extend(persisted(&orders.bar));
    lines.push(OVERFLOW.to_owned());
    lines.extend(persisted(&orders.overflow));
    if let Some((key, promoted)) = orders.pending.as_ref().filter(|(k, _)| !k.starts_with(SESSION)) {
        lines.push(PENDING.to_owned());
        lines.push(format!("{} {key}", if *promoted { "promote" } else { "demote" }));
    }
    lines.push(END.to_owned());
    lines.join("\n")
}

/// The orders from `Orders` (`orders`), else from the older `Order` and `OverflowOrder` values.
pub fn decode(orders: Option<&str>, order: Option<&str>, overflow: Option<&str>) -> Orders {
    if let Some(stored) = orders.and_then(parse) {
        return stored;
    }
    let lines = |s: Option<&str>| s.map_or_else(Vec::new, |s| s.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect());
    Orders { bar: lines(order), overflow: lines(overflow), pending: None }
}

fn parse(text: &str) -> Option<Orders> {
    let mut lines = text.lines().filter(|l| !l.is_empty());
    if lines.next()? != HEADER || lines.next()? != BAR {
        return None;
    }
    let mut out = Orders::default();
    let mut section = BAR;
    for line in lines {
        match (section, line) {
            (OVERFLOW, END) => return Some(out),
            (PENDING, END) if out.pending.is_some() => return Some(out),
            (BAR, OVERFLOW) => section = OVERFLOW,
            (OVERFLOW, PENDING) => section = PENDING,
            (BAR, id) => out.bar.push(id.to_owned()),
            (OVERFLOW, id) => out.overflow.push(id.to_owned()),
            (PENDING, entry) if out.pending.is_none() => {
                let (verb, key) = entry.split_once(' ')?;
                let promoted = match verb {
                    "promote" => true,
                    "demote" => false,
                    _ => return None,
                };
                out.pending = Some((key.to_owned(), promoted));
            }
            _ => return None,
        }
    }
    // No end marker: the value was cut.
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn orders(bar: &[&str], overflow: &[&str]) -> Orders {
        Orders { bar: s(bar), overflow: s(overflow), pending: None }
    }

    #[test]
    fn both_orders_go_in_one_value_and_come_back() {
        let bar = s(&["{GUID-1}", "501:c:\\onedrive.exe"]);
        let overflow = s(&["101:c:\\b-icons.exe", &format!("{SESSION}0x10/1"), "100:c:\\b-icons.exe"]);
        let text = encode(&Orders { bar: bar.clone(), overflow, pending: None });
        assert_eq!(text, "explorust tray orders 1\n[bar]\n{GUID-1}\n501:c:\\onedrive.exe\n[overflow]\n101:c:\\b-icons.exe\n100:c:\\b-icons.exe\n[end]");
        assert_eq!(decode(Some(&text), Some("old"), Some("older")), Orders { bar, overflow: s(&["101:c:\\b-icons.exe", "100:c:\\b-icons.exe"]), pending: None });
        assert_eq!(decode(Some(&encode(&Orders::default())), None, None), Orders::default());
    }

    #[test]
    fn a_pending_promotion_comes_back_with_the_orders() {
        let stored = Orders { bar: s(&["a", "b"]), overflow: s(&["c"]), pending: Some(("b".into(), true)) };
        let text = encode(&stored);
        assert!(text.ends_with("[overflow]\nc\n[pending]\npromote b\n[end]"), "{text}");
        assert_eq!(decode(Some(&text), None, None), stored);
        let demoted = Orders { pending: Some(("c".into(), false)), ..stored.clone() };
        assert_eq!(decode(Some(&encode(&demoted)), None, None), demoted);
        // A session key means nothing after a restart: not stored.
        let session = Orders { pending: Some((format!("{SESSION}0x10/1"), true)), ..stored };
        assert_eq!(decode(Some(&encode(&session)), None, None).pending, None);
    }

    #[test]
    fn the_two_older_values_are_read_when_the_new_one_is_missing_or_cut() {
        let legacy = orders(&["a"], &["x"]);
        assert_eq!(decode(None, Some("a\nb"), Some("x")), orders(&["a", "b"], &["x"]));
        assert_eq!(decode(None, Some("a"), None), orders(&["a"], &[]));
        assert_eq!(decode(Some("explorust tray orders 2\n..."), Some("a"), Some("x")), legacy);
        assert_eq!(decode(None, None, None), Orders::default());
        // A value cut anywhere before its end marker: the older values.
        let whole = encode(&Orders { bar: s(&["{GUID-1}", "501:c:\\one.exe"]), overflow: s(&["101:c:\\b-icons.exe", "100:c:\\b-icons.exe"]), pending: Some(("100:c:\\b-icons.exe".into(), true)) });
        for cut in 0..whole.len() {
            if whole.is_char_boundary(cut) {
                assert_eq!(decode(Some(&whole[..cut]), Some("a"), Some("x")), legacy, "cut at {cut}: {:?}", &whole[..cut]);
            }
        }
    }
}
