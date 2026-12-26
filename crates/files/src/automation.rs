//! The members of Explorer's window object (`IWebBrowser2`) that scripts use through
//! `Shell.Application.Windows()`.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Member {
    Name,
    Hwnd,
    FullName,
    Path,
    LocationName,
    LocationUrl,
    /// The folder view: `Document.Folder`, `Document.SelectedItems()`.
    Document,
    /// `Application` and `Parent`: the window itself, as in Explorer.
    Myself,
    Visible,
    Busy,
    ReadyState,
    Left,
    Top,
    Width,
    Height,
    GoBack,
    GoForward,
    Navigate,
    Refresh,
    Quit,
}

/// Each member with its names (lowercase, the first is the one of the dispid) and its dispids in
/// `exdisp.idl`.
const MEMBERS: [(&str, i32, Member); 23] = [
    ("name", 0, Member::Name),
    ("hwnd", -515, Member::Hwnd),
    ("fullname", 400, Member::FullName),
    ("path", 401, Member::Path),
    ("locationname", 210, Member::LocationName),
    ("locationurl", 211, Member::LocationUrl),
    ("document", 203, Member::Document),
    ("application", 200, Member::Myself),
    ("parent", 201, Member::Myself),
    ("visible", 402, Member::Visible),
    ("busy", 212, Member::Busy),
    ("readystate", -525, Member::ReadyState),
    ("left", 206, Member::Left),
    ("top", 207, Member::Top),
    ("width", 208, Member::Width),
    ("height", 209, Member::Height),
    ("goback", 100, Member::GoBack),
    ("goforward", 101, Member::GoForward),
    ("navigate", 104, Member::Navigate),
    ("navigate2", 500, Member::Navigate),
    ("refresh", -550, Member::Refresh),
    ("refresh2", 105, Member::Refresh),
    ("quit", 300, Member::Quit),
];

pub fn dispid(name: &str) -> Option<i32> {
    MEMBERS.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(name)).map(|(_, id, _)| *id)
}

pub fn member(dispid: i32) -> Option<Member> {
    MEMBERS.iter().find(|(_, id, _)| *id == dispid).map(|(_, _, member)| *member)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_find_a_member_by_any_case_of_its_name() {
        assert_eq!(dispid("LocationURL"), Some(211));
        assert_eq!(dispid("HWND"), Some(-515));
        assert_eq!(dispid("Document"), Some(203));
        assert_eq!(dispid("Navigate2"), Some(500));
        assert_eq!(dispid("ExecWB"), None);
    }

    #[test]
    fn every_dispid_answers_to_one_member() {
        for (name, id, member_) in MEMBERS {
            assert_eq!(member(id), Some(member_), "{name}");
            assert_eq!(MEMBERS.iter().filter(|(_, other, _)| *other == id).count(), 1, "{name}");
        }
        assert_eq!(member(502), None);
    }
}
