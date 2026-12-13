use std::{ffi::c_void, ptr::NonNull};

unsafe extern "C" {
    fn sentence_new(nbest: u32) -> *mut c_void;
    fn sentence_clear(ime: *mut c_void);
    fn sentence_free(ime: *mut c_void);
    fn sentence_read(
        ime: *mut c_void,
        keys: *const u8,
        len: usize,
        out: *mut u8,
        capacity: usize,
        margin: *mut f32,
    ) -> usize;
}

pub struct Sentences {
    ptr: NonNull<c_void>,
    pub margin: f32,
}

impl Drop for Sentences {
    fn drop(&mut self) {
        unsafe { sentence_free(self.ptr.as_ptr()) }
    }
}

impl Sentences {
    pub fn new(nbest: u32) -> Option<Self> {
        NonNull::new(unsafe { sentence_new(nbest) }).map(|p| Self { ptr: p, margin: 0. })
    }

    pub fn clear(&mut self) {
        unsafe { sentence_clear(self.ptr.as_ptr()) }
    }

    pub fn decode<'a>(
        &mut self,
        keys: &str,
        buf: &'a mut [u8],
    ) -> impl Iterator<Item = (&'a str, &'a str)> + use<'a> {
        let size = unsafe {
            sentence_read(
                self.ptr.as_ptr(),
                keys.as_ptr(),
                keys.len(),
                buf.as_mut_ptr(),
                buf.len(),
                &mut self.margin,
            )
        };
        let mut fields = std::str::from_utf8(&buf[..size])
            .unwrap_or_default()
            .split_terminator('\0');
        std::iter::from_fn(move || Some((fields.next()?, fields.next()?)))
    }
}

#[test]
fn incremental_decoding_matches_new_context_after_edits() {
    let mut live = Sentences::new(4).unwrap();
    let mut fresh = Sentences::new(4).unwrap();
    for keys in [
        "jintianxiawu",
        "jintianxiawuyou",
        "jintianxiawuyoukong",
        "jintianxiawuyoukong",
        "jintianxiawu",
        "liu'dian'ban'chu'fa",
        "qingquerenhuiyishijian",
    ] {
        fresh.clear();
        let mut a = [0; 1024];
        let mut b = [0; 1024];
        let expected = fresh.decode(keys, &mut a).collect::<Vec<_>>();
        assert!(!expected.is_empty());
        assert_eq!(live.decode(keys, &mut b).collect::<Vec<_>>(), expected);
        assert_eq!(live.margin, fresh.margin);
    }
}
