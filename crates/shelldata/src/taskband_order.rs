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

fn resolve_record(bytes: &[u8]) -> Option<&[u8]> {
    const HEADER: [u8; 20] = [
        76, 0, 0, 0, 1, 20, 2, 0, 0, 0, 0, 0, 192, 0, 0, 0, 0, 0, 0, 70,
    ];
    let len = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    let record = bytes.get(..4usize.checked_add(len)?)?;
    (len >= 76 && record[4..].starts_with(&HEADER)).then_some(record)
}

fn split(mut rest: &[u8], record: fn(&[u8]) -> Option<&[u8]>) -> (Vec<Option<&[u8]>>, &[u8]) {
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
