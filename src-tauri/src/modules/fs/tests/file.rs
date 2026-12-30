use super::*;

#[test]
fn file_reads_stop_at_one_byte_over_the_limit() {
    // Even a source whose metadata understated its size cannot grow the
    // read past the sentinel byte used to report TooLarge.
    let bytes = read_bounded(std::io::repeat(b'x').take(1000), 32).unwrap();
    assert_eq!(bytes.len(), 33);
}

#[cfg(unix)]
#[tokio::test]
async fn devices_and_fifos_never_reach_editor_reads() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("pipe");
    let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let linked_device = dir.path().join("zero-link");
    std::os::unix::fs::symlink("/dev/zero", &linked_device).unwrap();
    for path in [
        Path::new("/dev/zero"),
        Path::new("/dev/null"),
        &fifo,
        &linked_device,
    ] {
        assert!(read_file_sync(path, false)
            .err()
            .unwrap()
            .contains("regular"));
        assert!(read_file_sync(path, true)
            .err()
            .unwrap()
            .contains("regular"));
        assert!(fs_stat(path.to_string_lossy().into_owned(), None, None)
            .await
            .err()
            .unwrap()
            .contains("regular"));
    }
}

#[test]
fn canonical_wsl_paths_keep_the_distro_namespace() {
    assert_eq!(
        canonical_wsl_path("//wsl.localhost/Ubuntu/home/me/target", "Ubuntu").unwrap(),
        "/home/me/target"
    );
    assert_eq!(
        canonical_wsl_path("//wsl$/Ubuntu/home/Target", "Ubuntu").unwrap(),
        "/home/Target"
    );
    assert_eq!(
        canonical_wsl_path("C:/work/target", "Ubuntu").unwrap(),
        "/mnt/c/work/target"
    );
    assert_eq!(
        canonical_wsl_path("//wsl.localhost/Ubuntu", "Ubuntu").unwrap(),
        "/"
    );
    assert!(canonical_wsl_path("//wsl.localhost/Ubuntu-other/file", "Ubuntu").is_err());
    assert!(canonical_wsl_path("//remote/share/file", "Ubuntu").is_err());
}

#[cfg(windows)]
#[tokio::test]
async fn local_file_links_reject_leaf_and_parent_reparse_points() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("file"), "safe").unwrap();
    let local = dir.path().join("local-link");
    let remote = dir.path().join("remote-link");
    // An unelevated Windows user can only create symlinks with Developer
    // Mode on. Without it there is no link to test, so skip like the task
    // worktree tests do. Any other failure still fails the test.
    for (original, link) in [
        (target.as_path(), local.as_path()),
        (
            Path::new(r"\\terax-unreachable.invalid\share"),
            remote.as_path(),
        ),
    ] {
        if let Err(error) = std::os::windows::fs::symlink_dir(original, link) {
            assert!(
                crate::modules::git::task_worktree::link_privilege_missing(&error, true),
                "symlink: {error}"
            );
            eprintln!("skipped: creating a symlink needs Developer Mode or an elevated shell");
            return;
        }
    }
    for path in [&local, &local.join("file"), &remote, &remote.join("file")] {
        let path = super::super::to_canon(path);
        assert!(fs_stat(path.clone(), None, Some(true))
            .await
            .err()
            .unwrap()
            .contains("reparse"));
        assert!(fs_canonicalize(path, None, Some(true))
            .await
            .err()
            .unwrap()
            .contains("reparse"));
    }
    let plain = super::super::to_canon(target.join("file"));
    assert_eq!(
        fs_stat(plain.clone(), None, Some(true)).await.unwrap().size,
        4
    );
    assert_eq!(
        fs_canonicalize(plain.clone(), None, Some(true))
            .await
            .unwrap(),
        super::super::to_canon(std::fs::canonicalize(&plain).unwrap())
    );
}

#[tokio::test]
async fn local_file_links_reject_network_paths_before_filesystem_access() {
    for path in [
        r"\\server\share\file",
        "//server/share/file",
        r"/\server/share/file",
        r"\/server\share\file",
        r"\\?\C:\file",
        r"\\.\pipe\name",
        r"/\?\UNC\server\share",
        r"\/.\pipe\name",
    ] {
        let expected = "network and device paths are not local file links";
        assert_eq!(
            fs_stat(path.into(), None, Some(true)).await.err().unwrap(),
            expected
        );
        assert_eq!(
            fs_canonicalize(path.into(), None, Some(true))
                .await
                .unwrap_err(),
            expected
        );
        assert!(validate_link_path(path, None).is_ok());
    }
}

#[cfg(unix)]
#[tokio::test]
async fn link_parent_segments_resolve_after_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    let external = dir.path().join("external");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(external.join("build")).unwrap();
    std::fs::write(external.join("main.ts"), "outside").unwrap();
    std::fs::write(workspace.join("main.ts"), "inside").unwrap();
    std::os::unix::fs::symlink(external.join("build"), workspace.join("build")).unwrap();
    let path = workspace
        .join("build/../main.ts")
        .to_string_lossy()
        .into_owned();
    assert_eq!(
        fs_stat(path.clone(), None, Some(true)).await.unwrap().size,
        7
    );
    assert_eq!(
        fs_canonicalize(path, None, Some(true)).await.unwrap(),
        super::super::to_canon(std::fs::canonicalize(external.join("main.ts")).unwrap())
    );
}

#[test]
fn read_file_classifies_utf8_as_text() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("a.txt");
    std::fs::write(&f, b"hello world").unwrap();
    match read_file_sync(&f, false).unwrap() {
        ReadResult::Text {
            content,
            size,
            mtime,
        } => {
            assert_eq!(content, "hello world");
            assert_eq!(size, 11);
            assert!(mtime > 0);
        }
        _ => panic!("expected text"),
    }
}

#[test]
fn read_file_detects_binary_via_null_byte() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("a.bin");
    std::fs::write(&f, b"PNG\0\x89image").unwrap();
    assert!(matches!(
        read_file_sync(&f, false).unwrap(),
        ReadResult::Binary { .. }
    ));
}

#[test]
fn read_file_detects_binary_via_invalid_utf8() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("a.bin");
    // Invalid UTF-8 with no null byte: must still classify as binary.
    std::fs::write(&f, [0xff, 0xfe, 0xfd, 0xfc]).unwrap();
    assert!(matches!(
        read_file_sync(&f, false).unwrap(),
        ReadResult::Binary { .. }
    ));
}

#[test]
fn a_renamed_markdown_file_and_an_existing_draft_keep_their_pdf_source() {
    let dir = tempfile::tempdir().unwrap();
    let markdown = dir.path().join("notes.md");
    let pdf = dir.path().join("notes.pdf");
    let source = "%PDF-1.7\r\n1 0 obj << >> endobj\r\n%%EOF\r\n";
    std::fs::write(&markdown, source).unwrap();
    std::fs::rename(markdown, &pdf).unwrap();
    assert!(matches!(
        read_file_sync(&pdf, false).unwrap(),
        ReadResult::Text { content, .. } if content == source
    ));

    let preview = read_editor_file_sync(&pdf, false, false).unwrap();
    assert!(matches!(preview.file, ReadResult::Binary { .. }));
    let draft = read_editor_file_sync(&pdf, false, true).unwrap();
    assert!(matches!(draft.file, ReadResult::Text { content, .. } if content == source));
    let expected = content_version(source.as_bytes());
    assert_eq!(draft.version.unwrap().hash, expected.hash);
    assert_eq!(preview.version.unwrap().hash, expected.hash);

    std::fs::write(&pdf, b"%PDF-1.7\n\0").unwrap();
    let binary = read_editor_file_sync(&pdf, false, true).unwrap();
    assert!(matches!(binary.file, ReadResult::Binary { .. }));
    assert!(binary.version.is_none());
}

#[test]
fn editor_treats_a_pdf_as_binary_even_when_it_is_valid_utf8() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("doc.pdf");
    std::fs::write(
        &f,
        b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog >>\nendobj\ntrailer\n<< /Root 1 0 R >>\n%%EOF\n",
    )
    .unwrap();
    assert!(matches!(
        read_editor_file_sync(&f, false, false).unwrap().file,
        ReadResult::Binary { .. }
    ));
}

#[test]
fn pdf_detection_requires_a_matching_extension_and_header() {
    let dir = tempfile::tempdir().unwrap();
    let header = "%PDF-1.7\nexample\n";
    for (name, text) in [
        ("example.txt", header),
        ("README", header),
        ("notes.pdf", "plain text"),
        ("header-only.pdf", header),
        ("example.pdf", "%PDF-1.7\nThe trailer ends with %%EOF\n"),
        ("markers.pdf", "%PDF-1.7\nNo document here\n%%EOF\n"),
        ("example.pdf", "%PDF-1.7 is the header\n%%EOF\n"),
        ("notes.pdf", "%PDF-example"),
    ] {
        let path = dir.path().join(name);
        std::fs::write(&path, text).unwrap();
        assert!(matches!(
            read_editor_file_sync(&path, false, false).unwrap().file,
            ReadResult::Text { content, .. } if content == text
        ));
    }
    let path = dir.path().join("report.PdF");
    std::fs::write(&path, b"%PDF-1.7\r\n1 0 obj\n<< >>\nendobj\n%%EOF\r\n").unwrap();
    assert!(matches!(
        read_editor_file_sync(&path, false, false).unwrap().file,
        ReadResult::Binary { .. }
    ));
}

#[test]
fn pdf_object_mentions_preserve_utf8_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.PdF");
    for text in [
        "%PDF-1.7\nnotes mention endobj here\n%%EOF\n",
        "%PDF-1.7\r\nnotendobj\r\n%%EOF\r\n",
        "%PDF-1.7\rendobj\r1 0 obj\r%%EOF",
        "%PDF-1.7\n% 1 0 obj\nendobj\n%%EOF",
        "%PDF-1.7\n1 x obj\nendobj\n%%EOF",
        "%PDF-1.7\n1 0 obj\nexample endobj here\n%%EOF",
        "%PDF-1.7\n1 0 obj\nplain text\nendobj\n%%EOF",
        "%PDF-1.7\n1 0 obj\n<< example\nendobj\n%%EOF",
        "%PDF-1.7\n1 0 obj\n<< plain prose >>\nendobj\n%%EOF\n",
        "%PDF-1.7\nExample: 1 0 obj << >> endobj in notes\n%%EOF",
        "%PDF-1.7\n1 0 obj << /Kind plain prose >> endobj\n%%EOF",
        "%PDF-1.7\n1 0 obj << /Kind >> endobj\n%%EOF",
        "%PDF-1.7\n1 0 obj <</Label<not hex>>>endobj\n%%EOF",
        "%PDF-1.7\n1 0 obj\n<< /Kind (>> endobj) \n%%EOF\n",
        "%PDF-1.7\n1 0 obj\n<< /Kind (a >>\nendobj\n%%EOF\n",
        "%PDF-1.7\n1 0 obj\n<< /Kind (name) % >>\nendobj\n%%EOF",
        "%PDF-1.7\n1 0 obj\n<< >>\n% endobj\n%%EOF",
        "\u{feff}%PDF-1.7\n1 0 obj\n<< >>\nendobj\n%%EOF\n",
    ] {
        std::fs::write(&path, text).unwrap();
        assert!(matches!(
            read_editor_file_sync(&path, false, false).unwrap().file,
            ReadResult::Text { content, .. } if content == text
        ));
    }
}

#[test]
fn pdf_object_headers_and_comments_span_lines() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("split.pdf");
    for object in [
        "1 0\nobj\n<< /Type /Catalog >>\nendobj",
        "1\n0 obj\n<< /Kind (50%) >> endobj % >>",
        "1 % number\n0 % generation\nobj % catalog\n<<\n/Type /Catalog\n>>\nendobj",
        "1 0 obj<< /Label (text \\(50%\\)) >> endobj % >>",
        "1 0 obj << /Type /Catalog /Other << /Name (a (b) % >>) >> >> endobj",
        "1 0 obj <</Label<41>>>endobj",
        "1 0 obj <</Label<4 1>>>endobj",
        "1 0 obj <</Value 2 0 R/Flags [true false null]>>endobj",
    ] {
        std::fs::write(&path, format!("%PDF-1.7\n{object}\n%%EOF\n")).unwrap();
        assert!(
            matches!(
                read_editor_file_sync(&path, false, false).unwrap().file,
                ReadResult::Binary { .. }
            ),
            "{object}"
        );
    }
}

#[test]
fn pdf_cross_reference_can_follow_a_scalar_first_object() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("objects.pdf");
    let mut pdf = String::from("%PDF-1.7\n");
    let mut xref = String::from("xref\n0 4\n0000000000 65535 f \n");
    for (id, object) in [
        (1, "0"),
        (2, "<< /Type /Catalog /Pages 3 0 R >>"),
        (3, "<< /Type /Pages /Kids [] /Count 1 0 R >>"),
    ] {
        xref.push_str(&format!("{:010} 00000 n \n", pdf.len()));
        pdf.push_str(&format!("{id} 0 obj\n{object}\nendobj\n"));
    }
    let offset = pdf.len();
    pdf.push_str(&xref);
    pdf.push_str(&format!(
        "trailer\n<< /Size 4 /Root 2 0 R >>\nstartxref\n{offset}\n%%EOF\n"
    ));
    std::fs::write(&path, pdf).unwrap();
    assert!(matches!(
        read_editor_file_sync(&path, false, false).unwrap().file,
        ReadResult::Binary { .. }
    ));
    let text = "%PDF-1.7\nxref examples\nstartxref\n999999\n%%EOF";
    std::fs::write(&path, text).unwrap();
    assert!(
        matches!(read_editor_file_sync(&path, false, false).unwrap().file, ReadResult::Text { content, .. } if content == text)
    );
}

#[test]
fn pdf_detection_uses_the_opened_name_and_accepts_cr_lines() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("doc.pdf");
    let alias = dir.path().join("notes.txt");
    std::fs::write(
        &path,
        "%PDF-1.7\n1 0 obj % root\n<< /Kind (50%) >> endobj % done\n%%EOF",
    )
    .unwrap();
    assert!(matches!(
        read_editor_file_sync(&path, false, false).unwrap().file,
        ReadResult::Binary { .. }
    ));
    std::fs::write(&path, "%PDF-1.7\n1 0 obj<<>>endobj\n%%EOF").unwrap();
    assert!(matches!(
        read_editor_file_sync(&path, false, false).unwrap().file,
        ReadResult::Binary { .. }
    ));
    let text = "%PDF-1.4\r12\t0 obj\r<< >>\r  endobj \r%%EOF\r";
    std::fs::write(&path, text).unwrap();
    std::fs::hard_link(&path, &alias).unwrap();
    assert!(matches!(
        read_editor_file_sync(&path, false, false).unwrap().file,
        ReadResult::Binary { .. }
    ));
    assert!(matches!(
        read_editor_file_sync(&alias, false, false).unwrap().file,
        ReadResult::Text { content, .. } if content == text
    ));
}

#[test]
fn force_lifts_the_default_size_limit() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("big.txt");
    std::fs::write(&f, vec![b'a'; (MAX_READ_BYTES + 1) as usize]).unwrap();
    assert!(matches!(
        read_file_sync(&f, false).unwrap(),
        ReadResult::TooLarge { .. }
    ));
    assert!(matches!(
        read_file_sync(&f, true).unwrap(),
        ReadResult::Text { .. }
    ));
}

#[test]
fn overwrites_existing_target() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("note.txt");
    std::fs::write(&target, b"old").unwrap();
    write_atomic(&target, b"new").unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"new");
}

#[cfg(unix)]
#[test]
fn does_not_follow_legacy_staging_symlink() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside.txt");
    std::fs::write(&outside, b"untouched").unwrap();

    let target = dir.path().join("note.txt");
    // Pre-stage a symlink at the legacy deterministic staging path.
    let legacy = dir.path().join(".note.txt.terax.tmp");
    symlink(&outside, &legacy).unwrap();

    write_atomic(&target, b"payload").unwrap();

    assert_eq!(std::fs::read(&target).unwrap(), b"payload");
    // The pre-staged symlink target must not have been written through.
    assert_eq!(std::fs::read(&outside).unwrap(), b"untouched");
}
