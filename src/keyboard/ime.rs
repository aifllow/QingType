use std::{ffi::c_void, ptr::NonNull};

unsafe extern "C" {
    fn sentence_new() -> *mut c_void;
    fn sentence_free(ime: *mut c_void);
    fn sentence_read(
        ime: *mut c_void,
        keys: *const u8,
        len: usize,
        out: *mut u8,
        capacity: usize,
    ) -> usize;
}

pub struct Sentences(NonNull<c_void>);

impl Drop for Sentences {
    fn drop(&mut self) {
        unsafe { sentence_free(self.0.as_ptr()) }
    }
}

impl Sentences {
    pub fn new() -> Option<Self> {
        NonNull::new(unsafe { sentence_new() }).map(Self)
    }

    pub fn decode<'a>(
        &mut self,
        keys: &str,
        buf: &'a mut [u8],
    ) -> impl Iterator<Item = (&'a str, &'a str)> + use<'a> {
        let size = unsafe {
            sentence_read(
                self.0.as_ptr(),
                keys.as_ptr(),
                keys.len(),
                buf.as_mut_ptr(),
                buf.len(),
            )
        };
        let mut fields = std::str::from_utf8(&buf[..size])
            .unwrap_or_default()
            .split_terminator('\0');
        std::iter::from_fn(move || Some((fields.next()?, fields.next()?)))
    }
}
