pub fn simplified(text: &str) -> Option<String> {
    use std::ffi::{CStr, CString, c_char, c_void};
    #[link(name = "libopencc.so.1.1", kind = "dylib", modifiers = "+verbatim")]
    unsafe extern "C" {
        fn opencc_open(path: *const c_char) -> *mut c_void;
        fn opencc_close(handle: *mut c_void) -> i32;
        fn opencc_convert_utf8(
            handle: *mut c_void,
            input: *const c_char,
            size: usize,
        ) -> *mut c_char;
        fn opencc_convert_utf8_free(output: *mut c_char);
    }
    let original = CString::new(text).ok()?;
    unsafe {
        let handle = opencc_open(c"/usr/share/opencc/t2s.json".as_ptr());
        if handle.is_null() || handle as isize == -1 {
            return None;
        }
        let output = opencc_convert_utf8(handle, original.as_ptr(), text.len());
        opencc_close(handle);
        if output.is_null() {
            return None;
        }
        let value = CStr::from_ptr(output).to_str().ok().map(str::to_owned);
        opencc_convert_utf8_free(output);
        value
    }
}
