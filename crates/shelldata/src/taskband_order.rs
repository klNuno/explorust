/// Reorders complete pin records while preserving the bytes around them.
pub fn permute_favorites(blob: &[u8], order: &[usize]) -> Option<Vec<u8>> {
    let (records, suffix) = split(blob, super::record);
    if !matches!(suffix.first(), None | Some(0xff)) {
        return None;
    }
    permute(blob, order, records, suffix)
}

/// Maps the requested pin identities to their current slots, leaving unrelated slots in place.
pub fn pin_permutation(blob: &[u8], ordered_pidls: &[&[u8]]) -> Option<Vec<usize>> {
    let (records, suffix) = split(blob, super::record);
    if !matches!(suffix.first(), None | Some(0xff)) {
        return None;
    }
    let mut slots = Vec::with_capacity(ordered_pidls.len());
    for &pidl in ordered_pidls {
        let mut matching = records.iter().enumerate().filter(|(_, record)| {
            record.is_some_and(|record| &record[5..] == pidl)
        });
        let (slot, _) = matching.next()?;
        if matching.next().is_some() || slots.contains(&slot) {
            return None;
        }
        slots.push(slot);
    }
    let mut destinations = slots.clone();
    destinations.sort_unstable();
    let mut order: Vec<_> = (0..records.len()).collect();
    for (destination, source) in destinations.into_iter().zip(slots) {
        order[destination] = source;
    }
    Some(order)
}

/// Reorders FavoritesResolve's length-prefixed MS-SHLLINK records. Its slot order
/// corresponds to Favorites; the stored links do not all contain the same PIDL bytes.
pub fn permute_resolve(blob: &[u8], order: &[usize]) -> Option<Vec<u8>> {
    let (records, suffix) = split(blob, resolve_record);
    if !suffix.is_empty() {
        return None;
    }
    permute(blob, order, records, suffix)
}

/// Orders the Shell Links by their target identities in the final Favorites list.
pub fn align_resolve<T: Eq>(
    favorites: &[u8],
    resolve: &[u8],
    identity: impl Fn(&[u8]) -> Option<T>,
) -> Option<Vec<u8>> {
    let (pins, suffix) = split(favorites, super::record);
    if !matches!(suffix.first(), None | Some(0xff)) {
        return None;
    }
    let (links, suffix) = split(resolve, resolve_record);
    if !suffix.is_empty() || pins.len() != links.len() {
        return None;
    }
    let targets = links
        .iter()
        .map(|link| identity(resolve_target(link.as_ref()?)?))
        .collect::<Option<Vec<_>>>()?;
    let mut order = Vec::with_capacity(pins.len());
    for pin in pins {
        let key = identity(&pin?[5..])?;
        let mut matching = targets.iter().enumerate().filter(|(_, target)| **target == key);
        let (slot, _) = matching.next()?;
        if matching.next().is_some() {
            return None;
        }
        order.push(slot);
    }
    permute(resolve, &order, links, suffix)
}

const LINK_HEADER_SIZE: usize = 76;

pub(super) fn resolve_record(bytes: &[u8]) -> Option<&[u8]> {
    const HEADER: [u8; 20] = [
        76, 0, 0, 0, 1, 20, 2, 0, 0, 0, 0, 0, 192, 0, 0, 0, 0, 0, 0, 70,
    ];
    let len = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    let record = bytes.get(..4usize.checked_add(len)?)?;
    (len >= LINK_HEADER_SIZE && record[4..].starts_with(&HEADER)).then_some(record)
}

pub(super) fn resolve_target(record: &[u8]) -> Option<&[u8]> {
    // MS-SHLLINK: HasLinkTargetIDList gates the u16 size and IDList after the header.
    let link = record.get(4..)?;
    const HAS_LINK_TARGET_ID_LIST: u32 = 1;
    let flags = u32::from_le_bytes(link.get(20..24)?.try_into().ok()?);
    if flags & HAS_LINK_TARGET_ID_LIST == 0 {
        return None;
    }
    let start = LINK_HEADER_SIZE + 2;
    let len = u16::from_le_bytes(link.get(LINK_HEADER_SIZE..start)?.try_into().ok()?);
    let pidl = link.get(start..start + usize::from(len))?;
    super::valid_pidl(pidl).then_some(pidl)
}

pub(super) fn split(mut rest: &[u8], record: fn(&[u8]) -> Option<&[u8]>) -> (Vec<Option<&[u8]>>, &[u8]) {
    let mut records = Vec::new();
    while let Some(entry) = record(rest) {
        records.push(Some(entry));
        rest = &rest[entry.len()..];
    }
    (records, rest)
}

fn permute(
    blob: &[u8],
    order: &[usize],
    mut records: Vec<Option<&[u8]>>,
    suffix: &[u8],
) -> Option<Vec<u8>> {
    if order.len() != records.len() {
        return None;
    }
    let mut out = Vec::with_capacity(blob.len());
    for &index in order {
        out.extend_from_slice(records.get_mut(index)?.take()?);
    }
    out.extend_from_slice(suffix);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(tag: u8, id: u8) -> [u8; 10] {
        [tag, 5, 0, 0, 0, 3, 0, id, 0, 0]
    }

    #[test]
    fn moves_whole_records_and_round_trips_opaque_bytes() {
        let a = record(0, 1);
        let b = record(0x39, 2);
        let suffix = [0xff, 0x91, 0x92];
        let original = [&a[..], &b, &suffix].concat();
        let swapped = permute_favorites(&original, &[1, 0]).unwrap();
        assert_eq!(swapped, [&b[..], &a, &suffix].concat());
        assert_eq!(permute_favorites(&swapped, &[1, 0]), Some(original));
    }

    #[test]
    fn refuses_a_bad_record_or_invalid_permutation() {
        let a = record(0, 1);
        let b = record(0, 2);
        let malformed = [&a[..], &b[..7]].concat();
        assert_eq!(permute_favorites(&malformed, &[0, 1]), None);
        assert_eq!(permute_favorites(&malformed, &[0]), None);
        let good = [&a[..], &b].concat();
        assert_eq!(permute_favorites(&good, &[0]), None);
        assert_eq!(permute_favorites(&good, &[0, 0]), None);
        assert_eq!(permute_favorites(&good, &[0, 2]), None);
    }

    #[test]
    fn reordering_old_pins_keeps_new_records_at_their_current_slots() {
        let a = record(0, 1);
        let b = record(0, 2);
        let added = record(0, 3);
        let another = record(0, 4);
        let original = [&another[..], &a, &added, &b, &[0xff]].concat();
        let order = pin_permutation(&original, &[&b[5..], &a[5..]]).unwrap();
        assert_eq!(order, [0, 3, 2, 1]);
        assert_eq!(
            permute_favorites(&original, &order).unwrap(),
            [&another[..], &b, &added, &a, &[0xff]].concat()
        );
    }

    #[test]
    fn rejects_missing_and_ambiguous_pin_identities() {
        let a = record(0, 1);
        let b = record(0, 2);
        assert_eq!(pin_permutation(&a, &[&b[5..]]), None);
        assert_eq!(pin_permutation(&[a, a].concat(), &[&a[5..]]), None);
        assert_eq!(pin_permutation(&a, &[&a[5..], &a[5..]]), None);
    }

    fn link_target(pidl: &[u8], opaque: u8) -> Vec<u8> {
        let mut header = [0u8; LINK_HEADER_SIZE];
        header[..20].copy_from_slice(&[
            76, 0, 0, 0, 1, 20, 2, 0, 0, 0, 0, 0, 192, 0, 0, 0, 0, 0, 0, 70,
        ]);
        header[20] = 1;
        let len = (header.len() + 2 + pidl.len() + 1) as u32;
        let size = (pidl.len() as u16).to_le_bytes();
        [&len.to_le_bytes()[..], &header, &size, pidl, &[opaque]].concat()
    }

    #[test]
    fn realigns_resolve_by_link_targets_and_preserves_opaque_bytes() {
        let first = record(0, 1);
        let second = record(0, 2);
        let first_link = link_target(&first[5..], 0x91);
        let second_link = link_target(&second[5..], 0x92);
        let favorites = [first, second].concat();
        let resolve = [&second_link[..], &first_link].concat();
        assert_eq!(
            align_resolve(&favorites, &resolve, |pidl| pidl.get(2).copied()),
            Some([first_link, second_link].concat())
        );
    }

    #[test]
    fn unknown_or_ambiguous_resolve_targets_are_rejected() {
        let first = record(0, 1);
        let second = record(0, 2);
        let favorites = [first, second].concat();
        let link = link_target(&first[5..], 0x91);
        let duplicate = [&link[..], &link].concat();
        assert!(align_resolve(&favorites, &duplicate, |pidl| pidl.get(2).copied()).is_none());
        let mut invalid = link_target(&second[5..], 0x92);
        invalid[4 + 20] = 0;
        let missing = [&link[..], &invalid].concat();
        assert!(align_resolve(&favorites, &missing, |pidl| pidl.get(2).copied()).is_none());
    }

    #[test]
    fn reorders_length_prefixed_shell_links_without_reencoding_them() {
        fn link(payload: &[u8]) -> Vec<u8> {
            let mut header = [0u8; 76];
            header[..20].copy_from_slice(&[
                76, 0, 0, 0, 1, 20, 2, 0, 0, 0, 0, 0, 192, 0, 0, 0, 0, 0, 0, 70,
            ]);
            let len = (header.len() + payload.len()) as u32;
            [&len.to_le_bytes()[..], &header, payload].concat()
        }
        let a = link(b"payload for A");
        let b = link(b"B\0\0");
        let original = [&a[..], &b].concat();
        assert_eq!(
            permute_resolve(&original, &[1, 0]),
            Some([&b[..], &a].concat())
        );
        assert_eq!(permute_resolve(&original, &[0]), None);
        assert_eq!(
            permute_resolve(&original[..original.len() - 1], &[0, 1]),
            None
        );
    }
}
