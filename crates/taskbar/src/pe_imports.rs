//! Finds where a loaded 64-bit PE image calls an imported function: the import address table
//! slots named in its import and delay-import directories. Pure: it reads the image as mapped in
//! memory (offsets are RVAs), so the tests build one by hand.

const IMPORT_DIRECTORY: usize = 1;
const DELAY_IMPORT_DIRECTORY: usize = 13;
const PE32_PLUS: u16 = 0x20b;
const ORDINAL_FLAG: u64 = 1 << 63;
/// `IMAGE_DELAYLOAD_DESCRIPTOR::Attributes`: the descriptor holds RVAs, not addresses.
const DELAY_RVA_BASED: u32 = 1;

fn u16_at(image: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(image.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn u32_at(image: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(image.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn u64_at(image: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(image.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

/// The RVA of data directory `index`, None when the image has none there.
fn directory(image: &[u8], index: usize) -> Option<usize> {
    let pe = u32_at(image, 0x3c)? as usize;
    if image.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let optional = pe + 24;
    if u16_at(image, optional)? != PE32_PLUS || index >= u32_at(image, optional + 108)? as usize {
        return None;
    }
    let rva = u32_at(image, optional + 112 + 8 * index)? as usize;
    (rva != 0).then_some(rva)
}

/// Whether the hint/name entry at `rva` names `function`.
fn names(image: &[u8], rva: usize, function: &str) -> bool {
    let Some(name) = rva.checked_add(2) else { return false };
    let Some(end) = name.checked_add(function.len()) else { return false };
    image.get(name..end) == Some(function.as_bytes()) && image.get(end) == Some(&0)
}

/// Walks one DLL's thunks: `lookup` names them, `slots` is the table the loader patches.
fn walk(image: &[u8], lookup: usize, slots: usize, function: &str, found: &mut Vec<usize>) {
    for i in 0.. {
        let Some(thunk) = u64_at(image, lookup + 8 * i) else { return };
        if thunk == 0 {
            return;
        }
        let slot = slots + 8 * i;
        // A slot outside the image is never returned: the caller writes through it.
        if thunk & ORDINAL_FLAG == 0 && names(image, thunk as usize, function) && u64_at(image, slot).is_some() {
            found.push(slot);
        }
    }
}

/// The RVAs of the slots `image` calls `function` through, from both import directories.
pub fn slots(image: &[u8], function: &str) -> Vec<usize> {
    let mut found = Vec::new();
    if let Some(table) = directory(image, IMPORT_DIRECTORY) {
        // IMAGE_IMPORT_DESCRIPTOR, 20 bytes: OriginalFirstThunk, TimeDateStamp, ForwarderChain,
        // Name, FirstThunk; an all-zero one ends the table.
        for d in (table..).step_by(20) {
            let (Some(original), Some(name), Some(first)) = (u32_at(image, d), u32_at(image, d + 12), u32_at(image, d + 16)) else {
                break;
            };
            if name == 0 && first == 0 {
                break;
            }
            let lookup = if original != 0 { original } else { first };
            walk(image, lookup as usize, first as usize, function, &mut found);
        }
    }
    if let Some(table) = directory(image, DELAY_IMPORT_DIRECTORY) {
        // IMAGE_DELAYLOAD_DESCRIPTOR, 32 bytes: Attributes, DllNameRVA, ModuleHandleRVA,
        // ImportAddressTableRVA, ImportNameTableRVA, then three more; no name ends the table.
        for d in (table..).step_by(32) {
            let (Some(attributes), Some(name), Some(slots), Some(lookup)) =
                (u32_at(image, d), u32_at(image, d + 4), u32_at(image, d + 12), u32_at(image, d + 16))
            else {
                break;
            };
            if name == 0 {
                break;
            }
            if attributes & DELAY_RVA_BASED != 0 {
                walk(image, lookup as usize, slots as usize, function, &mut found);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mapped image: headers with both directories, then the tables at fixed RVAs.
    struct Image(Vec<u8>);

    impl Image {
        const PE: usize = 0x80;

        fn new() -> Image {
            let mut image = Image(vec![0; 0x1000]);
            image.put32(0x3c, Self::PE as u32);
            image.0[Self::PE..Self::PE + 4].copy_from_slice(b"PE\0\0");
            image.put16(Self::PE + 24, PE32_PLUS);
            image.put32(Self::PE + 24 + 108, 16);
            image
        }

        fn put16(&mut self, at: usize, v: u16) {
            self.0[at..at + 2].copy_from_slice(&v.to_le_bytes());
        }

        fn put32(&mut self, at: usize, v: u32) {
            self.0[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }

        fn put64(&mut self, at: usize, v: u64) {
            self.0[at..at + 8].copy_from_slice(&v.to_le_bytes());
        }

        fn directory(&mut self, index: usize, rva: usize) {
            self.put32(Self::PE + 24 + 112 + 8 * index, rva as u32);
        }

        /// A hint/name entry at `at`.
        fn name(&mut self, at: usize, name: &str) {
            self.0[at + 2..at + 2 + name.len()].copy_from_slice(name.as_bytes());
        }

        /// Thunks at `at`, ending with a zero: names by RVA, or ordinals.
        fn thunks(&mut self, at: usize, thunks: &[u64]) {
            for (i, &t) in thunks.iter().enumerate() {
                self.put64(at + 8 * i, t);
            }
        }
    }

    #[test]
    fn a_delay_loaded_import_is_found_in_its_address_table() {
        let mut image = Image::new();
        image.directory(DELAY_IMPORT_DIRECTORY, 0x200);
        // USER32.dll: GetWindowBand, then CreateWindowInBand; slots at 0x600.
        image.put32(0x200, DELAY_RVA_BASED);
        image.put32(0x204, 0x300);
        image.put32(0x20c, 0x600);
        image.put32(0x210, 0x400);
        image.thunks(0x400, &[0x500, 0x520]);
        image.name(0x500, "GetWindowBand");
        image.name(0x520, "CreateWindowInBand");
        assert_eq!(slots(&image.0, "CreateWindowInBand"), vec![0x608]);
        assert_eq!(slots(&image.0, "GetWindowBand"), vec![0x600]);
    }

    #[test]
    fn a_plain_import_is_found_and_a_longer_name_is_not_a_match() {
        let mut image = Image::new();
        image.directory(IMPORT_DIRECTORY, 0x200);
        // One DLL: an ordinal, CreateWindowInBandEx, CreateWindowInBand; slots at 0x700.
        image.put32(0x200, 0x400);
        image.put32(0x20c, 0x300);
        image.put32(0x210, 0x700);
        image.thunks(0x400, &[ORDINAL_FLAG | 12, 0x500, 0x540]);
        image.name(0x500, "CreateWindowInBandEx");
        image.name(0x540, "CreateWindowInBand");
        assert_eq!(slots(&image.0, "CreateWindowInBand"), vec![0x710]);
        assert_eq!(slots(&image.0, "CreateWindowInBandEx"), vec![0x708]);
    }

    #[test]
    fn both_directories_are_read_and_old_address_based_delay_tables_are_skipped() {
        let mut image = Image::new();
        image.directory(IMPORT_DIRECTORY, 0x200);
        image.put32(0x200, 0x400);
        image.put32(0x20c, 0x300);
        image.put32(0x210, 0x700);
        image.thunks(0x400, &[0x500]);
        image.name(0x500, "CreateWindowInBand");
        image.directory(DELAY_IMPORT_DIRECTORY, 0x240);
        // An address-based descriptor, then an RVA-based one.
        image.put32(0x244, 0x300);
        image.put32(0x24c, 0x800);
        image.put32(0x250, 0x440);
        image.put32(0x260, DELAY_RVA_BASED);
        image.put32(0x264, 0x310);
        image.put32(0x26c, 0x900);
        image.put32(0x270, 0x440);
        image.thunks(0x440, &[0x500]);
        assert_eq!(slots(&image.0, "CreateWindowInBand"), vec![0x700, 0x900]);
    }

    #[test]
    fn a_damaged_or_foreign_image_yields_nothing() {
        assert!(slots(&[], "CreateWindowInBand").is_empty());
        let mut image = Image::new();
        image.put16(Image::PE + 24, 0x10b);
        image.directory(IMPORT_DIRECTORY, 0x200);
        assert!(slots(&image.0, "CreateWindowInBand").is_empty());
        let mut image = Image::new();
        // A table that runs off the end of the image.
        image.directory(DELAY_IMPORT_DIRECTORY, 0xff0);
        image.put32(0xff4, 0x300);
        assert!(slots(&image.0, "CreateWindowInBand").is_empty());
    }

    #[test]
    fn a_slot_past_the_image_is_never_returned() {
        let mut image = Image::new();
        image.directory(DELAY_IMPORT_DIRECTORY, 0x200);
        // The name table is valid, the address table starts at the image's last bytes.
        image.put32(0x200, DELAY_RVA_BASED);
        image.put32(0x204, 0x300);
        image.put32(0x20c, 0xffc);
        image.put32(0x210, 0x400);
        image.thunks(0x400, &[0x500]);
        image.name(0x500, "CreateWindowInBand");
        assert!(slots(&image.0, "CreateWindowInBand").is_empty());
    }
}
