//! Dense columns with the same slice access for heap and file-backed storage.

use bytemuck::{Pod, cast_slice, cast_slice_mut};
use memmap2::{MmapMut, MmapOptions};
use std::fs::File;
use std::io::{self, Write};
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};

pub(super) enum Arena<T> {
    Heap(Vec<T>),
    File(Mapped),
}

pub(super) struct Mapped {
    view: MmapMut,
    // Keep the deletion-on-close handle alive until the view has been unmapped.
    _file: File,
    directory: PathBuf,
    len: usize,
}

impl Mapped {
    fn new<T: Pod>(directory: &Path, values: &[T], capacity: usize) -> io::Result<Self> {
        let bytes = capacity
            .checked_mul(size_of::<T>())
            .ok_or_else(|| io::Error::other("arena size overflow"))?;
        let mut file = scratch(directory)?;
        let data = cast_slice(values);
        file.write_all(data)?;
        // Allocate the backing store before mapping, so an out-of-space error can fall back
        // to a Vec before any page is accessed through the view.
        let zero = [0; 64 << 10];
        let mut remaining = bytes - data.len();
        while remaining != 0 {
            let write = remaining.min(zero.len());
            file.write_all(&zero[..write])?;
            remaining -= write;
        }
        // SAFETY: this handle owns a file created unnamed or opened exclusively at creation.
        // Its length never changes while mapped and the view is only accessed via Arena.
        let view = unsafe { MmapOptions::new().map_mut(&file)? };
        Ok(Self {
            view,
            _file: file,
            directory: directory.to_owned(),
            len: values.len(),
        })
    }

    fn data<T: Pod>(&self) -> &[T] {
        cast_slice(&self.view[..self.len * size_of::<T>()])
    }
}

#[cfg(windows)]
fn scratch(directory: &Path) -> io::Result<File> {
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    use windows::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(true)
        .create_new(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0);
    loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = directory.join(format!("arena-{}-{id}.tmp", std::process::id()));
        match options.open(&path) {
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
            Ok(file) => return Ok(file),
        }
    }
}

#[cfg(target_os = "linux")]
fn scratch(directory: &Path) -> io::Result<File> {
    use std::fs::OpenOptions;
    use std::os::unix::fs::OpenOptionsExt;
    // O_EXCL with O_TMPFILE also prevents linking the unnamed inode into the directory.
    OpenOptions::new()
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_TMPFILE | libc::O_EXCL)
        .open(directory)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn scratch(_: &Path) -> io::Result<File> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

impl<T> Default for Arena<T> {
    fn default() -> Self {
        Self::Heap(Vec::new())
    }
}

impl<T> From<Vec<T>> for Arena<T> {
    fn from(values: Vec<T>) -> Self {
        Self::Heap(values)
    }
}

impl<T: Pod> Deref for Arena<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        match self {
            Self::Heap(vec) => vec,
            Self::File(mapped) => mapped.data(),
        }
    }
}

impl<T: Pod> DerefMut for Arena<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        match self {
            Self::Heap(vec) => vec,
            Self::File(mapped) => cast_slice_mut(&mut mapped.view[..mapped.len * size_of::<T>()]),
        }
    }
}

impl<T: Pod> Arena<T> {
    pub fn capacity(&self) -> usize {
        match self {
            Self::Heap(vec) => vec.capacity(),
            Self::File(mapped) => mapped.view.len() / size_of::<T>(),
        }
    }

    pub fn mapped_bytes(&self) -> usize {
        match self {
            Self::Heap(_) => 0,
            Self::File(mapped) => mapped.view.len(),
        }
    }

    pub fn back(&mut self, directory: &Path) -> io::Result<()> {
        if let Self::Heap(vec) = self
            && vec.len() * size_of::<T>() >= 1 << 20
        {
            let capacity = vec.len() + (vec.len() / 100).max(4096 / size_of::<T>());
            *self = Self::File(Mapped::new(directory, vec, capacity)?);
        }
        Ok(())
    }

    pub fn with_backing<U: Pod>(&self, values: Vec<U>) -> Arena<U> {
        let mut arena = Arena::from(values);
        if let Self::File(mapped) = self {
            let _ = arena.back(&mapped.directory);
        }
        arena
    }

    /// Sealed segments never grow. Their maps need neither slack nor a minimum size.
    pub fn back_sealed(&mut self, directory: &Path) -> io::Result<()> {
        if let Self::Heap(vec) = self
            && !vec.is_empty()
        {
            *self = Self::File(Mapped::new(directory, vec, vec.len())?);
        }
        Ok(())
    }

    pub fn reserve_append(&mut self, count: usize, compact: bool) {
        let capacity = self.capacity();
        let len = self.len();
        if len + count <= capacity {
            return;
        }
        match self {
            Self::Heap(vec) => super::reserve_append(vec, count, compact),
            Self::File(mapped) => {
                let capacity =
                    (capacity + (capacity / 16).max(4096 / size_of::<T>())).max(len + count);
                *self = match Mapped::new(&mapped.directory, mapped.data::<T>(), capacity) {
                    Ok(next) => Self::File(next),
                    Err(_) => {
                        let mut vec = Vec::with_capacity(capacity);
                        vec.extend_from_slice(mapped.data());
                        Self::Heap(vec)
                    }
                };
            }
        }
    }

    pub fn resize(&mut self, len: usize, value: T) {
        let old = self.len();
        self.reserve_append(len.saturating_sub(old), true);
        match self {
            Self::Heap(vec) => vec.resize(len, value),
            Self::File(mapped) => {
                mapped.len = len;
                if len > old {
                    self[old..].fill(value);
                }
            }
        }
    }

    pub fn push(&mut self, value: T) {
        self.resize(self.len() + 1, value);
    }

    pub fn truncate(&mut self, len: usize) {
        match self {
            Self::Heap(vec) => vec.truncate(len),
            Self::File(mapped) => mapped.len = mapped.len.min(len),
        }
    }

    pub fn shrink_to_fit(&mut self) {
        if let Self::Heap(vec) = self {
            vec.shrink_to_fit();
        }
    }
}

#[cfg(all(test, any(windows, target_os = "linux")))]
mod tests {
    use super::*;

    #[test]
    fn mapped_growth_and_failed_remap_keep_edits() {
        let mut arena = Arena::from(vec![7u32; 1 << 18]);
        arena.back(&std::env::temp_dir()).unwrap();
        assert!(arena.mapped_bytes() > 0);
        arena[0] = 42;
        let len = arena.capacity() + 1;
        arena.resize(len, 19);
        assert!(arena.mapped_bytes() > 0);
        assert_eq!((arena[0], arena[len - 1]), (42, 19));

        let Arena::File(mapped) = &mut arena else {
            unreachable!()
        };
        mapped.directory = mapped.directory.join("explorust-unavailable-arena-dir");
        let len = arena.capacity() + 1;
        arena.resize(len, 25);
        assert_eq!(arena.mapped_bytes(), 0);
        assert_eq!((arena[0], arena[len - 1]), (42, 25));
    }
}
