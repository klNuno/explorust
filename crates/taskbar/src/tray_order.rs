//! The stored order of the notification icons, `HKCU\Software\explorust\NotificationArea`: the bar
//! order and the flyout order in one versioned value (`Orders`), so one registry write stores a
//! drop whole and a failed write leaves the previous generation. Builds before it wrote two values,
//! `Order` and `OverflowOrder`, read back when `Orders` is missing or unreadable. Pure logic, tested
//! on any OS.

use crate::tray_drop::persisted;

/// Name of the value.
pub const VALUE: &str = "Orders";
const HEADER: &str = "explorust tray orders 1";
const BAR: &str = "[bar]";
const OVERFLOW: &str = "[overflow]";

/// The value's text for these lists; session-only keys are left out.
pub fn encode(bar: &[String], overflow: &[String]) -> String {
    let mut lines = vec![HEADER.to_owned(), BAR.to_owned()];
    lines.extend(persisted(bar));
    lines.push(OVERFLOW.to_owned());
    lines.extend(persisted(overflow));
    lines.join("\n")
}

/// The bar and flyout lists from `Orders` (`orders`), else from the older `Order` and
/// `OverflowOrder` values.
pub fn decode(orders: Option<&str>, order: Option<&str>, overflow: Option<&str>) -> (Vec<String>, Vec<String>) {
    if let Some(lists) = orders.and_then(parse) {
        return lists;
    }
    let lines = |s: Option<&str>| s.map_or_else(Vec::new, |s| s.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect());
    (lines(order), lines(overflow))
}

fn parse(text: &str) -> Option<(Vec<String>, Vec<String>)> {
    let mut lines = text.lines();
    if lines.next()? != HEADER || lines.next()? != BAR {
        return None;
    }
    let (mut bar, mut overflow, mut in_overflow) = (Vec::new(), Vec::new(), false);
    for line in lines {
        match line {
            OVERFLOW if !in_overflow => in_overflow = true,
            "" => {}
            id if in_overflow => overflow.push(id.to_owned()),
            id => bar.push(id.to_owned()),
        }
    }
    in_overflow.then_some((bar, overflow))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tray_drop::SESSION;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn both_orders_go_in_one_value_and_come_back() {
        let bar = s(&["{GUID-1}", "501:c:\\onedrive.exe"]);
        let overflow = s(&["101:c:\\b-icons.exe", &format!("{SESSION}0x10/1"), "100:c:\\b-icons.exe"]);
        let text = encode(&bar, &overflow);
        assert_eq!(text, "explorust tray orders 1\n[bar]\n{GUID-1}\n501:c:\\onedrive.exe\n[overflow]\n101:c:\\b-icons.exe\n100:c:\\b-icons.exe");
        assert_eq!(decode(Some(&text), Some("old"), Some("older")), (bar, s(&["101:c:\\b-icons.exe", "100:c:\\b-icons.exe"])));
        assert_eq!(decode(Some(&encode(&[], &[])), None, None), (vec![], vec![]));
    }

    #[test]
    fn the_two_older_values_are_read_when_the_new_one_is_missing_or_cut() {
        assert_eq!(decode(None, Some("a\nb"), Some("x")), (s(&["a", "b"]), s(&["x"])));
        assert_eq!(decode(None, Some("a"), None), (s(&["a"]), vec![]));
        // A value cut before its flyout part, or another format: the older values.
        assert_eq!(decode(Some("explorust tray orders 1\n[bar]\nz"), Some("a"), Some("x")), (s(&["a"]), s(&["x"])));
        assert_eq!(decode(Some("explorust tray orders 2\n..."), Some("a"), None), (s(&["a"]), vec![]));
        assert_eq!(decode(None, None, None), (vec![], vec![]));
    }
}
