use std::{
    fs::{File, Metadata},
    io::Write,
    path::Path,
};

pub(super) fn write(
    target: &Path,
    bytes: &[u8],
    metadata: Option<&Metadata>,
    new_file: bool,
    recheck: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let parent = target.parent().ok_or("AI file path has no parent")?;
    let mut staged = Staged::new(parent)?;
    staged
        .file_mut()
        .write_all(bytes)
        .map_err(super::path_error)?;
    if let Some(metadata) = metadata {
        staged
            .file_mut()
            .set_permissions(metadata.permissions())
            .map_err(super::path_error)?;
    }
    staged.file_mut().sync_all().map_err(super::path_error)?;
    recheck()?;
    staged.persist(target, new_file)
}

#[cfg(unix)]
pub(super) use unix::create_tree;
#[cfg(unix)]
use unix::Staged;

#[cfg(unix)]
mod unix {
    use super::{File, Path};
    use std::io;
    use std::{
        ffi::{CStr, CString, OsStr},
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::{ffi::OsStrExt, fs::OpenOptionsExt},
        },
        path::PathBuf,
    };

    fn error() -> String {
        super::super::path_error(io::Error::last_os_error())
    }

    fn pin(path: &Path) -> Result<File, String> {
        let dir = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)
            .map_err(super::super::path_error)?;
        check_path(&dir, path)?;
        Ok(dir)
    }

    fn check_path(dir: &File, path: &Path) -> Result<(), String> {
        if super::super::opened_path(dir)? != path {
            return Err("AI directory changed during mutation".into());
        }
        Ok(())
    }

    fn component(name: &OsStr) -> Result<CString, String> {
        CString::new(name.as_bytes()).map_err(|_| "AI path contains NUL".into())
    }

    pub(super) struct Staged {
        directory: File,
        name: CString,
        file: File,
    }

    impl Staged {
        pub(super) fn new(parent: &Path) -> Result<Self, String> {
            let directory = pin(parent)?;
            let mut random = [0; 16];
            getrandom::fill(&mut random).map_err(|e| e.to_string())?;
            let name =
                CString::new(format!(".terax-{:032x}", u128::from_le_bytes(random))).unwrap();
            let fd = unsafe {
                libc::openat(
                    directory.as_raw_fd(),
                    name.as_ptr(),
                    libc::O_WRONLY
                        | libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_NOFOLLOW
                        | libc::O_CLOEXEC,
                    0o600 as libc::c_int,
                )
            };
            if fd < 0 {
                return Err(error());
            }
            Ok(Self {
                directory,
                name,
                file: unsafe { File::from_raw_fd(fd) },
            })
        }

        pub(super) fn file_mut(&mut self) -> &mut File {
            &mut self.file
        }

        pub(super) fn persist(self, target: &Path, new_file: bool) -> Result<(), String> {
            check_path(
                &self.directory,
                target.parent().ok_or("AI file path has no parent")?,
            )?;
            let name = component(target.file_name().ok_or("invalid AI file name")?)?;
            let dir = self.directory.as_raw_fd();
            let result = unsafe {
                if new_file {
                    libc::linkat(dir, self.name.as_ptr(), dir, name.as_ptr(), 0)
                } else {
                    libc::renameat(dir, self.name.as_ptr(), dir, name.as_ptr())
                }
            };
            if result != 0 {
                return Err(error());
            }
            Ok(())
        }
    }

    impl Drop for Staged {
        fn drop(&mut self) {
            unsafe { libc::unlinkat(self.directory.as_raw_fd(), self.name.as_ptr(), 0) };
        }
    }

    fn open_child(parent: &File, child: &CStr) -> Result<File, String> {
        let fd = unsafe {
            libc::openat(
                parent.as_raw_fd(),
                child.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(error());
        }
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    pub(in super::super) fn create_tree(
        target: &Path,
        check_cancelled: impl Fn() -> Result<(), String>,
    ) -> Result<(), String> {
        let mut names = Vec::new();
        let mut ancestor = target;
        while !ancestor.try_exists().map_err(super::super::path_error)? {
            names.push(
                ancestor
                    .file_name()
                    .ok_or("AI directory path has no name")?,
            );
            ancestor = ancestor.parent().ok_or("AI directory path has no parent")?;
        }
        if names.is_empty() {
            return Err(format!("already exists: {}", target.display()));
        }
        let mut directory = pin(ancestor)?;
        let mut path = PathBuf::from(ancestor);
        for name in names.into_iter().rev() {
            check_cancelled()?;
            let relative = component(name)?;
            check_path(&directory, &path)?;
            if unsafe {
                libc::mkdirat(
                    directory.as_raw_fd(),
                    relative.as_ptr(),
                    0o777 as libc::mode_t,
                )
            } != 0
            {
                return Err(error());
            }
            path.push(name);
            directory = open_child(&directory, &relative)?;
        }
        Ok(())
    }
}

#[cfg(windows)]
struct Staged {
    directory: File,
    file: tempfile::NamedTempFile,
}

#[cfg(windows)]
fn pin(path: &Path) -> Result<File, String> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    let file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(super::path_error)?;
    if super::opened_path(&file)? != path || !file.metadata().map_err(super::path_error)?.is_dir() {
        return Err("AI directory changed during mutation".into());
    }
    Ok(file)
}

#[cfg(windows)]
impl Staged {
    fn new(parent: &Path) -> Result<Self, String> {
        let directory = pin(parent)?;
        let file = tempfile::NamedTempFile::new_in(parent).map_err(super::path_error)?;
        Ok(Self { directory, file })
    }

    fn file_mut(&mut self) -> &mut File {
        self.file.as_file_mut()
    }

    fn persist(self, target: &Path, new_file: bool) -> Result<(), String> {
        if super::opened_path(&self.directory)?
            != target.parent().ok_or("AI file path has no parent")?
        {
            return Err("AI directory changed during mutation".into());
        }
        (if new_file {
            self.file.persist_noclobber(target)
        } else {
            self.file.persist(target)
        })
        .map(|_| ())
        .map_err(|error| super::path_error(error.error))
    }
}

#[cfg(windows)]
pub(super) fn create_tree(
    target: &Path,
    check_cancelled: impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    let mut names = Vec::new();
    let mut ancestor = target;
    while !ancestor.try_exists().map_err(super::path_error)? {
        names.push(
            ancestor
                .file_name()
                .ok_or("AI directory path has no name")?,
        );
        ancestor = ancestor.parent().ok_or("AI directory path has no parent")?;
    }
    if names.is_empty() {
        return Err(format!("already exists: {}", target.display()));
    }
    let mut path = ancestor.to_path_buf();
    let mut directory = pin(&path)?;
    for name in names.into_iter().rev() {
        check_cancelled()?;
        if super::opened_path(&directory)? != path {
            return Err("AI directory changed during mutation".into());
        }
        path.push(name);
        std::fs::create_dir(&path).map_err(super::path_error)?;
        directory = pin(&path)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/ai_runtime_mutation.rs"]
mod tests;
