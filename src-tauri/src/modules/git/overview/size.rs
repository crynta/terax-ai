use std::ffi::OsStr;
use std::fs::File;
use std::path::Path;

use serde::Serialize;

use super::{catalog::CHANGED, paths, GitError, Job, Result, WorkspaceRegistry};

pub(super) const ENTRY_LIMIT: usize = 250_000;
const MAX_PENDING: usize = 4096;
const MAX_DEPTH: usize = 128;
const LIMIT: &str = "The checkout is too large to measure in one scan.";

#[derive(Debug, Eq, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeSize {
    pub bytes: u64,
    pub files: u64,
}

pub(super) fn measure(
    job: &Job,
    registry: &WorkspaceRegistry,
    root: &Path,
    common: &Path,
    expected: paths::DirectoryId,
    limit: usize,
) -> Result<WorktreeSize> {
    job.check()?;
    if !registry.is_authorized(root) || !root.is_absolute() {
        return Err(GitError::Unsupported(CHANGED));
    }
    let dir = native::root(root)?;
    if paths::opened_directory_id(&dir)? != expected {
        return Err(GitError::Unsupported(CHANGED));
    }
    let mut scan = Scan {
        job,
        registry,
        common,
        left: limit.min(ENTRY_LIMIT),
        pending: 0,
        total: WorktreeSize { bytes: 0, files: 0 },
    };
    scan.walk(&dir, root, expected, 0)?;
    Ok(scan.total)
}

struct Scan<'a> {
    job: &'a Job,
    registry: &'a WorkspaceRegistry,
    common: &'a Path,
    left: usize,
    pending: usize,
    total: WorktreeSize,
}

enum Entry {
    Directory(native::FileId),
    File(u64),
    Skip,
}

impl Scan<'_> {
    // Keep only the ancestors open. Full paths are for policy checks only.
    fn walk(
        &mut self,
        dir: &File,
        path: &Path,
        id: paths::DirectoryId,
        depth: usize,
    ) -> Result<()> {
        let mut children = Vec::new();
        native::entries(dir, id.0 as _, |name, entry| {
            self.job.check()?;
            self.left = self
                .left
                .checked_sub(1)
                .ok_or(GitError::Unsupported(LIMIT))?;
            if name == ".git"
                || (self.common.parent() == Some(path) && self.common.file_name() == Some(name))
            {
                return Ok(());
            }
            match entry {
                Entry::Directory(child_id) => {
                    if self.pending >= MAX_PENDING || depth == MAX_DEPTH {
                        return Err(GitError::Unsupported(LIMIT));
                    }
                    children.push((name.to_owned(), child_id));
                    self.pending += 1;
                }
                Entry::File(bytes) => {
                    self.total.files += 1;
                    self.total.bytes = self
                        .total
                        .bytes
                        .checked_add(bytes)
                        .filter(|sum| *sum < (1 << 53))
                        .ok_or(GitError::Unsupported(LIMIT))?;
                }
                Entry::Skip => {}
            }
            Ok(())
        })?;
        for (name, expected) in children {
            self.job.check()?;
            self.pending -= 1;
            let child_path = path.join(&name);
            if !self.registry.is_authorized(&child_path) {
                return Err(GitError::Unsupported(CHANGED));
            }
            #[cfg(test)]
            super::tests::BEFORE_DESCENT.with(|hook| hook.get()(&child_path));
            let child = native::child(dir, &name)?;
            let child_id = paths::opened_directory_id(&child)?;
            if child_id.0 != id.0 || child_id.1 != expected {
                return Err(GitError::Unsupported(CHANGED));
            }
            self.walk(&child, &child_path, child_id, depth + 1)?;
            // Unix permits renaming open directories. Verify this parent
            // still names the child even on coarse timestamp filesystems.
            #[cfg(unix)]
            native::verify_child(dir, &name, id.0 as _, expected)?;
        }
        if paths::opened_directory_id(dir)? != id || !self.registry.is_authorized(path) {
            return Err(GitError::Unsupported(CHANGED));
        }
        Ok(())
    }
}

#[cfg(unix)]
mod native {
    use super::*;
    use std::ffi::{CStr, CString};
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;

    pub(super) type FileId = u64;
    const FLAGS: i32 = libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    #[cfg(target_os = "linux")]
    const SEARCH: i32 = libc::O_PATH;
    #[cfg(target_os = "macos")]
    const SEARCH: i32 = libc::O_SEARCH;
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    const SEARCH: i32 = libc::O_RDONLY;

    pub(super) fn root(path: &Path) -> Result<File> {
        let mut parts = path
            .strip_prefix("/")
            .map_err(|_| GitError::Unsupported(CHANGED))?
            .components();
        let Some(std::path::Component::Normal(root)) = parts.next_back() else {
            return Err(GitError::Unsupported(CHANGED));
        };
        let mut dir = File::options()
            .read(true)
            .custom_flags(SEARCH | FLAGS)
            .open("/")?;
        for part in parts {
            let std::path::Component::Normal(name) = part else {
                return Err(GitError::Unsupported(CHANGED));
            };
            dir = open(&dir, name, SEARCH)?;
        }
        child(&dir, root)
    }

    pub(super) fn child(parent: &File, name: &OsStr) -> Result<File> {
        open(parent, name, libc::O_RDONLY)
    }

    fn open(parent: &File, name: &OsStr, access: i32) -> Result<File> {
        let name = CString::new(name.as_bytes()).map_err(|_| GitError::Unsupported(CHANGED))?;
        // SAFETY: name is a single NUL-terminated component and parent stays open.
        let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), access | FLAGS) };
        if fd < 0 {
            return Err(io::Error::last_os_error().into());
        }
        // SAFETY: openat returned a new descriptor.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    struct Stream(*mut libc::DIR);

    impl Drop for Stream {
        fn drop(&mut self) {
            // SAFETY: the stream owns the duplicated descriptor.
            unsafe { libc::closedir(self.0) };
        }
    }

    fn metadata(dir: &File, name: &CStr) -> Result<libc::stat> {
        let mut stat = std::mem::MaybeUninit::uninit();
        // SAFETY: dir and name remain live and stat is writable.
        if unsafe {
            libc::fstatat(
                dir.as_raw_fd(),
                name.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } != 0
        {
            return Err(io::Error::last_os_error().into());
        }
        // SAFETY: fstatat succeeded.
        Ok(unsafe { stat.assume_init() })
    }

    pub(super) fn verify_child(
        parent: &File,
        name: &OsStr,
        device: libc::dev_t,
        expected: FileId,
    ) -> Result<()> {
        let name = CString::new(name.as_bytes()).map_err(|_| GitError::Unsupported(CHANGED))?;
        let stat = metadata(parent, &name)?;
        if stat.st_mode & libc::S_IFMT != libc::S_IFDIR
            || stat.st_dev != device
            || stat.st_ino != expected
        {
            return Err(GitError::Unsupported(CHANGED));
        }
        Ok(())
    }

    #[test]
    fn a_stable_device_boundary_is_skipped_before_descent() {
        let (_keep, root) = crate::modules::git::testutil::scratch();
        std::fs::create_dir(root.join("mount")).unwrap();
        std::fs::write(root.join("file"), b"content").unwrap();
        let dir = File::open(root).unwrap();
        let other: libc::dev_t = (paths::opened_directory_id(&dir).unwrap().0 ^ 1) as _;
        let mut skipped = 0;
        entries(&dir, other, |_, entry| {
            assert!(matches!(entry, Entry::Skip));
            skipped += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(skipped, 2);
    }

    pub(super) fn entries(
        dir: &File,
        device: libc::dev_t,
        mut visit: impl FnMut(&OsStr, Entry) -> Result<()>,
    ) -> Result<()> {
        let copy = dir.try_clone()?;
        // SAFETY: ownership of copy passes to the stream only on success.
        let stream = unsafe { libc::fdopendir(copy.as_raw_fd()) };
        if stream.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        std::mem::forget(copy);
        let stream = Stream(stream);
        loop {
            // SAFETY: readdir borrows the private stream. Reset errno to
            // distinguish end of directory from an incomplete read.
            let item = unsafe {
                #[cfg(target_os = "macos")]
                {
                    *libc::__error() = 0;
                }
                #[cfg(target_os = "linux")]
                {
                    *libc::__errno_location() = 0;
                }
                libc::readdir(stream.0)
            };
            if item.is_null() {
                let err = io::Error::last_os_error();
                return if err.raw_os_error() == Some(0) {
                    Ok(())
                } else {
                    Err(err.into())
                };
            }
            // SAFETY: d_name is NUL terminated and valid until the next readdir.
            let name = unsafe { CStr::from_ptr((*item).d_name.as_ptr()) };
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            let stat = metadata(dir, name)?;
            let entry = match stat.st_mode & libc::S_IFMT {
                _ if stat.st_dev != device => Entry::Skip,
                libc::S_IFDIR => Entry::Directory(stat.st_ino),
                libc::S_IFREG => Entry::File(stat.st_size as u64),
                _ => Entry::Skip,
            };
            visit(OsStr::from_bytes(name.to_bytes()), entry)?;
        }
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::ffi::OsString;
    use std::io;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use windows_sys::Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            NtCreateFile, FILE_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT,
            FILE_SYNCHRONOUS_IO_NONALERT,
        },
    };
    use windows_sys::Win32::{
        Foundation::{ERROR_NO_MORE_FILES, OBJ_DONT_REPARSE, UNICODE_STRING},
        Storage::FileSystem::{
            FileIdExtdDirectoryInfo, GetFileInformationByHandleEx, FILE_ATTRIBUTE_DIRECTORY,
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_ID_EXTD_DIR_INFO, FILE_LIST_DIRECTORY,
            FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE, SYNCHRONIZE,
        },
        System::IO::IO_STATUS_BLOCK,
    };

    pub(super) type FileId = [u8; 16];

    pub(super) fn root(path: &Path) -> Result<File> {
        let path = path
            .to_str()
            .and_then(|s| s.strip_prefix(r"\\?\"))
            .ok_or(GitError::Unsupported(CHANGED))?;
        open(None, OsStr::new(&format!(r"\??\{path}")))
    }

    pub(super) fn child(parent: &File, name: &OsStr) -> Result<File> {
        open(Some(parent), name)
    }

    fn open(parent: Option<&File>, name: &OsStr) -> Result<File> {
        let mut wide: Vec<_> = name.encode_wide().collect();
        let length = u16::try_from(wide.len() * 2).map_err(|_| GitError::Unsupported(LIMIT))?;
        let name = UNICODE_STRING {
            Length: length,
            MaximumLength: length,
            Buffer: wide.as_mut_ptr(),
        };
        let attrs = OBJECT_ATTRIBUTES {
            Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
            RootDirectory: parent.map_or(std::ptr::null_mut(), AsRawHandle::as_raw_handle),
            ObjectName: &name,
            Attributes: OBJ_DONT_REPARSE,
            ..Default::default()
        };
        let mut handle = std::ptr::null_mut();
        let mut status = IO_STATUS_BLOCK::default();
        // SAFETY: name and parent live through the synchronous open. Deny
        // delete sharing to pin the directory while its children are read.
        let result = unsafe {
            NtCreateFile(
                &mut handle,
                FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | FILE_TRAVERSE | SYNCHRONIZE,
                &attrs,
                &mut status,
                std::ptr::null(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                FILE_OPEN,
                FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
                std::ptr::null(),
                0,
            )
        };
        if result < 0 {
            return Err(GitError::Unsupported(CHANGED));
        }
        // SAFETY: the successful call returned a new owned handle.
        Ok(unsafe { File::from_raw_handle(handle) })
    }

    pub(super) fn entries(
        dir: &File,
        _device: u64,
        mut visit: impl FnMut(&OsStr, Entry) -> Result<()>,
    ) -> Result<()> {
        let mut buffer = vec![0u64; 2048];
        let capacity = std::mem::size_of_val(buffer.as_slice());
        loop {
            // SAFETY: buffer is aligned and writable for capacity bytes.
            let ok = unsafe {
                GetFileInformationByHandleEx(
                    dir.as_raw_handle(),
                    FileIdExtdDirectoryInfo,
                    buffer.as_mut_ptr().cast(),
                    capacity as u32,
                )
            };
            if ok == 0 {
                let err = io::Error::last_os_error();
                return if err.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
                    Ok(())
                } else {
                    Err(err.into())
                };
            }
            let mut offset: usize = 0;
            loop {
                if offset + size_of::<FILE_ID_EXTD_DIR_INFO>() > capacity
                    || !offset.is_multiple_of(8)
                {
                    return Err(GitError::Unsupported(CHANGED));
                }
                // SAFETY: the header fits at this aligned offset in the buffer.
                let info = unsafe {
                    &*buffer
                        .as_ptr()
                        .add(offset / 8)
                        .cast::<FILE_ID_EXTD_DIR_INFO>()
                };
                let start = offset + std::mem::offset_of!(FILE_ID_EXTD_DIR_INFO, FileName);
                let length = info.FileNameLength as usize;
                let next = info.NextEntryOffset as usize;
                let end = if next == 0 { capacity } else { offset + next };
                if length == 0
                    || !length.is_multiple_of(2)
                    || start + length > end
                    || end > capacity
                {
                    return Err(GitError::Unsupported(CHANGED));
                }
                // SAFETY: the variable-length UTF-16 name fits in this record.
                let name = unsafe {
                    std::slice::from_raw_parts(
                        buffer.as_ptr().cast::<u16>().add(start / 2),
                        length / 2,
                    )
                };
                let name = OsString::from_wide(name);
                if name != "." && name != ".." {
                    if Path::new(&name).file_name() != Some(name.as_os_str()) {
                        return Err(GitError::Unsupported(CHANGED));
                    }
                    let entry = if info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                        Entry::Skip
                    } else if info.FileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
                        Entry::Directory(info.FileId.Identifier)
                    } else {
                        Entry::File(info.EndOfFile as u64)
                    };
                    visit(&name, entry)?;
                }
                if next == 0 {
                    break;
                }
                offset = end;
            }
        }
    }
}
