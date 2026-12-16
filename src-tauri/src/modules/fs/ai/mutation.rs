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
    expected: Option<&[u8]>,
    recheck: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let parent = target.parent().ok_or("AI file path has no parent")?;
    let mut staged = Staged::new(parent, expected.is_some() && !new_file)?;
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
    staged.persist(target, new_file, expected)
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
            .custom_flags(SEARCH_DIRECTORY | libc::O_NOFOLLOW)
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
        parent: File,
        directory: File,
        name: CString,
        file: File,
        preserve: bool,
    }

    const CONTENT: &CStr = c"content";

    impl Staged {
        pub(super) fn new(parent: &Path, _reviewed: bool) -> Result<Self, String> {
            use std::os::unix::fs::MetadataExt;

            let parent = pin(parent)?;
            let mut random = [0; 16];
            getrandom::fill(&mut random).map_err(|e| e.to_string())?;
            let name =
                CString::new(format!(".terax-{:032x}", u128::from_le_bytes(random))).unwrap();
            if unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) } != 0 {
                return Err(error());
            }
            let directory = open_child(&parent, &name)?;
            let metadata = directory.metadata().map_err(super::super::path_error)?;
            if metadata.uid() != unsafe { libc::geteuid() } || metadata.mode() & 0o077 != 0 {
                return Err("AI staging directory is not private".into());
            }

            let fd = unsafe {
                libc::openat(
                    directory.as_raw_fd(),
                    CONTENT.as_ptr(),
                    libc::O_WRONLY
                        | libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_NOFOLLOW
                        | libc::O_CLOEXEC,
                    0o600 as libc::c_int,
                )
            };
            if fd < 0 {
                let err = error();
                unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) };
                return Err(err);
            }
            Ok(Self {
                parent,
                directory,
                name,
                file: unsafe { File::from_raw_fd(fd) },
                preserve: false,
            })
        }

        pub(super) fn file_mut(&mut self) -> &mut File {
            &mut self.file
        }

        pub(super) fn persist(
            mut self,
            target: &Path,
            new_file: bool,
            expected: Option<&[u8]>,
        ) -> Result<(), String> {
            let parent = target.parent().ok_or("AI file path has no parent")?;
            check_path(&self.parent, parent)?;
            let name = component(target.file_name().ok_or("invalid AI file name")?)?;
            let from = self.directory.as_raw_fd();
            let to = self.parent.as_raw_fd();
            let result = unsafe {
                if new_file {
                    libc::linkat(from, CONTENT.as_ptr(), to, name.as_ptr(), 0)
                } else if expected.is_some() {
                    #[cfg(target_os = "macos")]
                    {
                        libc::renameatx_np(
                            from,
                            CONTENT.as_ptr(),
                            to,
                            name.as_ptr(),
                            libc::RENAME_SWAP,
                        )
                    }
                    #[cfg(target_os = "linux")]
                    {
                        libc::renameat2(
                            from,
                            CONTENT.as_ptr(),
                            to,
                            name.as_ptr(),
                            libc::RENAME_EXCHANGE,
                        )
                    }
                } else {
                    libc::renameat(from, CONTENT.as_ptr(), to, name.as_ptr())
                }
            };
            if result != 0 {
                return Err(error());
            }
            if expected.is_some_and(|expected| !new_file && !self.displaced_matches(expected)) {
                self.preserve = true;
                let path = super::super::opened_path(&self.directory)
                    .unwrap_or_else(|_| parent.join(OsStr::from_bytes(self.name.to_bytes())));
                return Err(format!(
                    "file changed during AI write; displaced version saved at {}",
                    path.join("content").display()
                ));
            }
            Ok(())
        }

        fn displaced_matches(&self, expected: &[u8]) -> bool {
            use std::io::Read;
            let fd = unsafe {
                libc::openat(
                    self.directory.as_raw_fd(),
                    CONTENT.as_ptr(),
                    libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            if fd < 0 {
                return false;
            }
            let file = unsafe { File::from_raw_fd(fd) };
            if !file.metadata().is_ok_and(|meta| meta.is_file()) {
                return false;
            }
            let mut actual = Vec::with_capacity(expected.len());
            file.take(expected.len() as u64 + 1)
                .read_to_end(&mut actual)
                .is_ok()
                && actual == expected
        }
    }

    impl Drop for Staged {
        fn drop(&mut self) {
            if self.preserve {
                return;
            }
            unsafe {
                libc::unlinkat(self.directory.as_raw_fd(), CONTENT.as_ptr(), 0);
                if let (Ok(parent), Ok(staging)) = (
                    super::super::opened_path(&self.parent),
                    super::super::opened_path(&self.directory),
                ) {
                    if staging == parent.join(OsStr::from_bytes(self.name.to_bytes())) {
                        libc::unlinkat(
                            self.parent.as_raw_fd(),
                            self.name.as_ptr(),
                            libc::AT_REMOVEDIR,
                        );
                    }
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    const SEARCH_DIRECTORY: libc::c_int = libc::O_PATH | libc::O_DIRECTORY;
    #[cfg(target_os = "macos")]
    const SEARCH_DIRECTORY: libc::c_int = libc::O_SEARCH;

    fn open_child(parent: &File, child: &CStr) -> Result<File, String> {
        let fd = unsafe {
            libc::openat(
                parent.as_raw_fd(),
                child.as_ptr(),
                SEARCH_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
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
        create_tree_with_mode(target, check_cancelled, 0o777)
    }

    pub(in super::super) fn create_tree_with_mode(
        target: &Path,
        check_cancelled: impl Fn() -> Result<(), String>,
        mode: libc::mode_t,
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
        let mut names = names.into_iter().rev().peekable();
        while let Some(name) = names.next() {
            check_cancelled()?;
            let relative = component(name)?;
            check_path(&directory, &path)?;
            if unsafe { libc::mkdirat(directory.as_raw_fd(), relative.as_ptr(), mode) } != 0 {
                return Err(error());
            }
            if names.peek().is_some() {
                path.push(name);
                directory = open_child(&directory, &relative)?;
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
mod windows {
    use super::{File, Path};
    use std::{
        io::{self, Read},
        os::windows::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
            io::{AsRawHandle, FromRawHandle},
        },
        path::PathBuf,
        ptr,
    };
    use windows_sys::Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            NtCreateFile, FILE_CREATE, FILE_DIRECTORY_FILE, FILE_OPEN_REPARSE_POINT,
        },
    };
    use windows_sys::Win32::{
        Foundation::{LocalFree, GENERIC_READ, GENERIC_WRITE, OBJ_DONT_REPARSE, UNICODE_STRING},
        Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        },
        Storage::FileSystem::{
            FileDispositionInfo, FileRenameInfo, GetVolumeInformationByHandleW, ReplaceFileW,
            SetFileInformationByHandle, DELETE, FILE_ATTRIBUTE_REPARSE_POINT,
            FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_READ_ATTRIBUTES, FILE_RENAME_INFO, FILE_SHARE_READ, FILE_SHARE_WRITE,
            FILE_TRAVERSE,
        },
        System::{SystemServices::FILE_PERSISTENT_ACLS, IO::IO_STATUS_BLOCK},
    };

    fn path_error() -> String {
        super::super::path_error(io::Error::last_os_error())
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain([0]).collect()
    }

    pub(super) fn pin(path: &Path) -> Result<File, String> {
        let file = std::fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES | FILE_TRAVERSE)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map_err(super::super::path_error)?;
        if super::super::opened_path(&file)? != path
            || !file.metadata().is_ok_and(|metadata| {
                metadata.is_dir() && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
            })
        {
            return Err("AI directory changed during mutation".into());
        }
        Ok(file)
    }

    pub(super) struct PrivateDirectory {
        path: PathBuf,
        handle: Option<File>,
        preserve: bool,
    }

    impl PrivateDirectory {
        fn new(parent: &File, path: PathBuf) -> Result<Self, String> {
            let mut name: Vec<u16> = path
                .file_name()
                .ok_or("invalid AI staging directory name")?
                .encode_wide()
                .collect();
            let name_bytes = (name.len() * 2) as u16;
            let name = UNICODE_STRING {
                Length: name_bytes,
                MaximumLength: name_bytes,
                Buffer: name.as_mut_ptr(),
            };

            // Apply a protected ACL and obtain the new directory handle in one operation.
            let sddl: Vec<u16> = "D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)"
                .encode_utf16()
                .chain([0])
                .collect();
            let mut descriptor = ptr::null_mut();
            if unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl.as_ptr(),
                    SDDL_REVISION_1,
                    &mut descriptor,
                    ptr::null_mut(),
                )
            } == 0
            {
                return Err(path_error());
            }
            let attributes = OBJECT_ATTRIBUTES {
                Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
                RootDirectory: parent.as_raw_handle(),
                ObjectName: &name,
                Attributes: OBJ_DONT_REPARSE,
                SecurityDescriptor: descriptor.cast(),
                ..Default::default()
            };
            let mut status = IO_STATUS_BLOCK::default();
            let mut handle = ptr::null_mut();
            let result = unsafe {
                let result = NtCreateFile(
                    &mut handle,
                    FILE_READ_ATTRIBUTES | FILE_TRAVERSE,
                    &attributes,
                    &mut status,
                    ptr::null(),
                    0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    FILE_CREATE,
                    FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT,
                    ptr::null(),
                    0,
                );
                LocalFree(descriptor);
                result
            };
            if result < 0 {
                return Err(format!(
                    "could not create private AI staging directory: {result:#x}"
                ));
            }
            Ok(Self {
                handle: Some(unsafe { File::from_raw_handle(handle) }),
                path,
                preserve: false,
            })
        }
    }

    impl Drop for PrivateDirectory {
        fn drop(&mut self) {
            drop(self.handle.take());
            if !self.preserve {
                let _ = std::fs::remove_dir(&self.path);
            }
        }
    }

    pub(super) enum Staged {
        Direct(Direct),
        Reviewed {
            parent: File,
            file: tempfile::NamedTempFile,
            directory: PrivateDirectory,
        },
    }

    pub(super) struct Direct {
        parent: File,
        file: File,
        published: bool,
    }

    impl Direct {
        fn new(parent_path: &Path, parent: File) -> Result<Self, String> {
            let file = tempfile::Builder::new()
                .disable_cleanup(true)
                .make_in(parent_path, |path| {
                    std::fs::OpenOptions::new()
                        .write(true)
                        .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
                        .share_mode(FILE_SHARE_READ)
                        .create_new(true)
                        .open(path)
                })
                .map_err(super::super::path_error)?
                .into_file();
            Ok(Self {
                parent,
                file,
                published: false,
            })
        }

        fn persist(&mut self, target: &Path, new_file: bool) -> Result<(), String> {
            use std::mem::{offset_of, size_of, size_of_val};

            let filename = wide(target);
            let name_bytes = size_of_val(&filename[..filename.len() - 1]);
            let len = offset_of!(FILE_RENAME_INFO, FileName) + size_of_val(filename.as_slice());
            let len = len.max(size_of::<FILE_RENAME_INFO>());
            let mut buffer = vec![0usize; len.div_ceil(size_of::<usize>())];
            let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
            // The aligned buffer contains the fixed header and the variable-length UTF-16 name.
            unsafe {
                (*info).Anonymous.ReplaceIfExists = u8::from(!new_file);
                (*info).FileNameLength = name_bytes as u32;
                ptr::copy_nonoverlapping(
                    filename.as_ptr(),
                    buffer
                        .as_mut_ptr()
                        .cast::<u8>()
                        .add(offset_of!(FILE_RENAME_INFO, FileName))
                        .cast::<u16>(),
                    filename.len(),
                );
                if SetFileInformationByHandle(
                    self.file.as_raw_handle(),
                    FileRenameInfo,
                    info.cast(),
                    len as u32,
                ) == 0
                {
                    return Err(path_error());
                }
            }
            self.published = true;
            Ok(())
        }
    }

    impl Drop for Direct {
        fn drop(&mut self) {
            if !self.published {
                let info = FILE_DISPOSITION_INFO { DeleteFile: 1 };
                unsafe {
                    SetFileInformationByHandle(
                        self.file.as_raw_handle(),
                        FileDispositionInfo,
                        ptr::from_ref(&info).cast(),
                        size_of::<FILE_DISPOSITION_INFO>() as u32,
                    );
                }
            }
        }
    }

    impl Staged {
        pub(super) fn new(parent: &Path, reviewed: bool) -> Result<Self, String> {
            let parent_handle = pin(parent)?;
            if !reviewed {
                return Ok(Self::Direct(Direct::new(parent, parent_handle)?));
            }

            let mut flags = 0;
            if unsafe {
                GetVolumeInformationByHandleW(
                    parent_handle.as_raw_handle(),
                    ptr::null_mut(),
                    0,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    &mut flags,
                    ptr::null_mut(),
                    0,
                )
            } == 0
            {
                return Err(path_error());
            }
            if flags & FILE_PERSISTENT_ACLS == 0 {
                return Err("reviewed AI writes require a filesystem with persistent ACLs".into());
            }
            let mut random = [0; 16];
            getrandom::fill(&mut random).map_err(|e| e.to_string())?;
            let directory = PrivateDirectory::new(
                &parent_handle,
                parent.join(format!(".terax-{:032x}", u128::from_le_bytes(random),)),
            )?;
            let file = tempfile::NamedTempFile::new_in(&directory.path)
                .map_err(super::super::path_error)?;
            Ok(Self::Reviewed {
                parent: parent_handle,
                file,
                directory,
            })
        }

        pub(super) fn file_mut(&mut self) -> &mut File {
            match self {
                Self::Direct(direct) => &mut direct.file,
                Self::Reviewed { file, .. } => file.as_file_mut(),
            }
        }

        pub(super) fn persist(
            self,
            target: &Path,
            new_file: bool,
            expected: Option<&[u8]>,
        ) -> Result<(), String> {
            let parent = match &self {
                Self::Direct(direct) => &direct.parent,
                Self::Reviewed { parent, .. } => parent,
            };
            if super::super::opened_path(parent)?
                != target.parent().ok_or("AI file path has no parent")?
            {
                return Err("AI directory changed during mutation".into());
            }
            let (file, mut directory) = match self {
                Self::Direct(mut direct) => return direct.persist(target, new_file),
                Self::Reviewed {
                    file, directory, ..
                } => (file, directory),
            };
            // ReplaceFileW opens the replacement exclusively.
            let staged = file.into_temp_path();
            let expected = expected.ok_or("reviewed AI write requires original contents")?;
            let displaced = directory.path.join("displaced");
            if unsafe {
                ReplaceFileW(
                    wide(target).as_ptr(),
                    wide(&staged).as_ptr(),
                    wide(&displaced).as_ptr(),
                    0,
                    ptr::null(),
                    ptr::null(),
                )
            } == 0
            {
                let error = path_error();
                if std::fs::symlink_metadata(&displaced).is_ok() {
                    directory.preserve = true;
                    return Err(format!(
                        "AI write failed ({error}); displaced version saved at {}",
                        displaced.display()
                    ));
                }
                return Err(error);
            }
            if !displaced_matches(&displaced, expected) {
                directory.preserve = true;
                return Err(format!(
                    "file changed during AI write; displaced version saved at {}",
                    displaced.display()
                ));
            }
            let _ = std::fs::remove_file(displaced);
            Ok(())
        }
    }

    fn displaced_matches(path: &Path, expected: &[u8]) -> bool {
        let Ok(file) = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
        else {
            return false;
        };
        if !file.metadata().is_ok_and(|meta| {
            meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
        }) {
            return false;
        }
        let mut actual = Vec::with_capacity(expected.len());
        file.take(expected.len() as u64 + 1)
            .read_to_end(&mut actual)
            .is_ok()
            && actual == expected
    }
}

#[cfg(windows)]
use windows::{pin, Staged};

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
    let mut names = names.into_iter().rev().peekable();
    while let Some(name) = names.next() {
        check_cancelled()?;
        if super::opened_path(&directory)? != path {
            return Err("AI directory changed during mutation".into());
        }
        path.push(name);
        std::fs::create_dir(&path).map_err(super::path_error)?;
        if names.peek().is_some() {
            directory = pin(&path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/ai_runtime_mutation.rs"]
mod tests;
