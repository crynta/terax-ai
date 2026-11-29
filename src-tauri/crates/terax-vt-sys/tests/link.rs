use std::{ffi::CStr, ptr};

use terax_vt_sys::{
    GHOSTTY_SUCCESS, GHOSTTY_VT_VERSION, ghostty_terminal_free, ghostty_terminal_new,
    ghostty_terminal_vt_write, ghostty_version,
};

#[test]
fn links_pinned_terminal_library() {
    unsafe {
        let version = ghostty_version();
        assert!(!version.is_null());
        assert_eq!(
            CStr::from_ptr(version).to_bytes_with_nul(),
            GHOSTTY_VT_VERSION
        );

        let mut terminal = ptr::null_mut();
        assert_eq!(
            ghostty_terminal_new(ptr::null(), &mut terminal, 80, 24),
            GHOSTTY_SUCCESS
        );
        assert!(!terminal.is_null());
        let bytes = b"hello\x1b[31m world\r\n";
        ghostty_terminal_vt_write(terminal, bytes.as_ptr(), bytes.len());
        ghostty_terminal_free(terminal);
    }
}
