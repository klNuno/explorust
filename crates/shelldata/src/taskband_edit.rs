//! Edits Favorites and its corresponding FavoritesResolve records as a pair.

use super::{order, record, valid_pidl};

pub enum Edit<'a> {
    Append { pidl: &'a [u8], link: &'a [u8] },
    Remove(&'a [&'a [u8]]),
}

pub fn edit_pins(
    favorites: &[u8],
    resolve: &[u8],
    edit: Edit<'_>,
) -> Option<(Vec<u8>, Vec<u8>)> {
    let (pins, suffix) = order::split(favorites, record);
    let (links, resolve_rest) = order::split(resolve, order::resolve_record);
    if (!favorites.is_empty() && suffix.first() != Some(&0xff))
        || !resolve_rest.is_empty()
        || pins.len() != links.len()
    {
        return None;
    }
    let mut favorites = Vec::with_capacity(favorites.len());
    let mut resolve = Vec::with_capacity(resolve.len());
    for (pin, link) in pins.into_iter().zip(links) {
        let pin = pin?;
        if matches!(&edit, Edit::Remove(pidls) if pidls.contains(&&pin[5..])) {
            continue;
        }
        favorites.extend(pin);
        resolve.extend(link?);
    }
    if let Edit::Append { pidl, link } = edit {
        if !valid_pidl(pidl) {
            return None;
        }
        let link = resolve_entry(link)?;
        order::resolve_target(&link)?;
        favorites.push(0);
        favorites.extend(u32::try_from(pidl.len()).ok()?.to_le_bytes());
        favorites.extend(pidl);
        resolve.extend(link);
    }
    favorites.extend(if suffix.is_empty() { &[0xff] } else { suffix });
    Some((favorites, resolve))
}

/// Frames an MS-SHLLINK stream with the length used by FavoritesResolve.
pub fn resolve_entry(link: &[u8]) -> Option<Vec<u8>> {
    let mut entry = u32::try_from(link.len()).ok()?.to_le_bytes().to_vec();
    entry.extend(link);
    order::resolve_record(&entry)?;
    Some(entry)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(pidl: &[u8]) -> Vec<u8> {
        let mut link = vec![0; 76];
        link[..20].copy_from_slice(&[
            76, 0, 0, 0, 1, 20, 2, 0, 0, 0, 0, 0, 192, 0, 0, 0, 0, 0, 0, 70,
        ]);
        link[20] = 0x81;
        link[22] = 0x80;
        link.extend((pidl.len() as u16).to_le_bytes());
        link.extend(pidl);
        link.extend([0; 4]);
        link
    }

    #[test]
    fn appends_and_removes_one_native_pin_without_changing_the_other_records() {
        let existing = [3, 0, 1, 0, 0];
        let added = [3, 0, 2, 0, 0];
        let favorites = [0x39, 5, 0, 0, 0, 3, 0, 1, 0, 0, 0xff, 0x91];
        let existing_link = link(&existing);
        let resolve = [&(existing_link.len() as u32).to_le_bytes()[..], &existing_link].concat();
        let added_link = link(&added);
        let (after_favorites, after_resolve) = edit_pins(
            &favorites, &resolve, Edit::Append { pidl: &added, link: &added_link },
        ).expect("pin must persist in both values");
        assert_eq!(
            after_favorites,
            [&favorites[..10], &[0, 5, 0, 0, 0], &added, &favorites[10..]].concat(),
        );
        assert_eq!(
            after_resolve,
            [&resolve[..], &(added_link.len() as u32).to_le_bytes(), &added_link].concat(),
        );
        assert_eq!(
            edit_pins(&after_favorites, &after_resolve, Edit::Remove(&[&added])),
            Some((favorites.to_vec(), resolve)),
        );
    }
}
