use super::{Choice, Mode, Reading, han, protected};
use std::{ffi::c_void, ptr::NonNull, sync::LazyLock};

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

pub(super) struct Sentences(NonNull<c_void>);

impl Drop for Sentences {
    fn drop(&mut self) {
        unsafe { sentence_free(self.0.as_ptr()) }
    }
}

impl Sentences {
    pub fn new() -> Option<Self> {
        NonNull::new(unsafe { sentence_new() }).map(Self)
    }

    pub fn combine(&mut self, raw: &str, r: &mut Reading) -> bool {
        static PHRASES: LazyLock<Vec<&str>> =
            LazyLock::new(|| super::pinyin::phrases().map(|(word, _, _)| word).collect());
        let n = r.hint.split_whitespace().count();
        if !(5..=12).contains(&n) || r.choices[0].text.chars().count() != n {
            return false;
        }
        let canonical = r.hint.replace(' ', "'");
        let code = if r.mode == Mode::Full {
            raw
        } else {
            &canonical
        };
        let mut buf = [0u8; 512];
        let size = unsafe {
            sentence_read(
                self.0.as_ptr(),
                code.as_ptr(),
                code.len(),
                buf.as_mut_ptr(),
                buf.len(),
            )
        };
        let Ok(output) = std::str::from_utf8(&buf[..size]) else {
            return false;
        };
        let mut fields = output.split_terminator('\0');
        let mut lines = std::iter::from_fn(|| Some((fields.next()?, fields.next()?))).filter(
            |(word, sound)| {
                han(word)
                    && word.chars().count() == n
                    && (*sound == canonical
                        || r.mode == Mode::Full
                            && !raw.contains('\'')
                            && sound.split('\'').count() == n
                            && sound.replace('\'', "") == raw)
            },
        );
        let Some((first, sound)) = lines.next() else {
            return false;
        };
        let primary = &r.choices[0].text;
        let agreed = first == primary;
        let keep = agreed
            || n >= 8
            || protected(primary).iter().any(|w| !first.contains(w))
            || PHRASES
                .iter()
                .any(|w| primary.contains(w) && !first.contains(w));
        for (i, (text, sound)) in std::iter::once((first, sound))
            .chain(lines)
            .take(4)
            .enumerate()
        {
            let pos = if i == 0 { usize::from(keep) } else { i + 1 };
            if r.choices.iter().take(pos).any(|c| c.text == text) {
                continue;
            }
            r.choices.retain(|c| c.text != text);
            let mut choice = Choice::new(text.into(), r.mode);
            choice.alternate_split = sound != canonical;
            r.choices.insert(pos.min(r.choices.len()), choice);
        }
        agreed
    }
}

#[test]
fn both_layouts_use_the_same_syllables() {
    let mut model = Sentences::new().expect("整句语言模型不可用");
    for mode in [Mode::Double, Mode::Full] {
        let mut reading = Reading {
            mode,
            n: 10,
            complete: true,
            hint: "liu dian ban chu fa".into(),
            choices: vec![Choice::new("六点半处罚".into(), mode)],
        };
        model.combine("liudianbanchufa", &mut reading);
        assert!(reading.choices.iter().any(|c| c.text == "六点半出发"));
    }
}
