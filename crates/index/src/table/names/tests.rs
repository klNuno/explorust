use super::*;
use crate::table::{ROOT, Snapshot, SnapshotCursor, Table};

#[test]
fn every_match_survives_the_block_filter_at_each_byte_alignment() {
    let raw = "é winter-uniquenarrowneedle report_windows x0123456789\n".as_bytes();
    let mut names = Names::default();
    let mut substrings = Substrings::new();
    names.seal(raw, &mut Vec::new(), false, Some(&mut substrings));
    let chunk = names.chunk(0, 0..1);
    for start in 0..raw.len() {
        for end in start + 1..=raw.len() {
            assert!(chunk.might_match(&Needle::new(&raw[start..end])));
            assert!(substrings.might_match(&raw[start..end]));
        }
    }
    assert!(!substrings.might_match(b"rez"));
    substrings.record(b"re");
    substrings.record(b"rez");
    assert!(substrings.might_match(b"re"));
    assert!(substrings.might_match(b"ez"));
    assert!(substrings.might_match(b"rez"));
}

#[test]
fn compressed_names_match_raw_names_through_journal_slices_and_snapshot_reload() {
    let make_table = || {
        let mut table = Table::new();
        table.upsert(16, ROOT, "Été Folder", true, false, 0);
        for rec in 17..(ROWS as u32 * 4 + 16) {
            table.upsert(
                rec,
                16,
                &format!("Report-unusual-WORD-ÉTÉ-{rec}.TXT"),
                false,
                false,
                i64::from(rec),
            );
        }
        table
    };
    let mut packed = make_table();
    let mut raw = make_table();
    packed.compress_names();
    assert!(packed.fold.packed);
    assert!(packed.bytes() < raw.bytes());
    let check = |packed: &Table, raw: &Table| {
        for query in [
            "r",
            "re",
            "report",
            "usual-word",
            "été",
            "unusual-word-été-275.txt",
            "missing file",
        ] {
            assert_eq!(packed.query(query, 100), raw.query(query, 100), "{query}");
        }
        for rec in [
            16, 17, 18, 19, 256, 271, 272, 273, 275, 512, 792, 1039, 1040,
        ] {
            assert_eq!(packed.path(rec, "C:\\"), raw.path(rec, "C:\\"), "{rec}");
        }
    };
    check(&packed, &raw);
    for table in [&mut packed, &mut raw] {
        table.remove(17);
        table.upsert(272, ROOT, "Uniquenarrowneedle-ÉTÉ.txt", false, false, 0);
        assert!(table.compact_slice(ROWS + 3));
        table.upsert(1040, 16, "Report on the new YEAR.txt", false, false, 11);
        table.upsert(
            18,
            ROOT,
            "Renamed from the compacted prefix.txt",
            false,
            false,
            0,
        );
    }
    check(&packed, &raw);
    packed.compact();
    raw.compact();
    check(&packed, &raw);
    let cursor = SnapshotCursor {
        journal: 7,
        next: 42,
        boot: [1; 16],
    };
    let mut packed_bytes = Vec::new();
    let mut raw_bytes = Vec::new();
    Snapshot::write(&mut packed_bytes, &packed, cursor, &[], &[]).unwrap();
    Snapshot::write(&mut raw_bytes, &raw, cursor, &[], &[]).unwrap();
    assert_eq!(packed_bytes, raw_bytes);
    let restored = Snapshot::read_if(&packed_bytes[..], packed_bytes.len() as u64, |_| true)
        .unwrap()
        .unwrap();
    check(&packed, &restored.names);
}
