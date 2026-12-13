use super::{Choice, Mode, Reading, Span, tail};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr::null_mut;
use std::rc::Rc;
use tempfile::TempDir;

const BLOCK: usize = 4;
const OVERLAP: usize = 2;
const WINDOW: usize = 16;

fn segmented(sounds: &[&str]) -> bool {
    sounds.len() > WINDOW || sounds.len() > BLOCK + 2 * OVERLAP && sounds.iter().any(|s| initial(s))
}

type Handle = *mut c_void;
type Text = *mut c_char;

#[repr(C)]
struct Tokens {
    data: *const u32,
    len: u32,
}

#[link(name = "libglib-2.0.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn g_free(p: Handle);
    fn g_array_new(zero: i32, clear: i32, size: u32) -> *mut Tokens;
    fn g_array_free(a: *mut Tokens, free: i32) -> Handle;
}

#[link(name = "libpinyin.so.15", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn pinyin_init(data: *const c_char, user: *const c_char) -> Handle;
    fn pinyin_fini(ctx: Handle);
    fn pinyin_set_options(ctx: Handle, flags: u32) -> bool;
    fn pinyin_set_double_pinyin_scheme(ctx: Handle, scheme: u32) -> bool;
    fn pinyin_alloc_instance(ctx: Handle) -> Handle;
    fn pinyin_free_instance(i: Handle);
    fn pinyin_reset(i: Handle) -> bool;
    fn pinyin_guess_sentence(i: Handle) -> bool;
    fn pinyin_guess_candidates(i: Handle, offset: usize, options: u32) -> bool;
    fn pinyin_get_n_candidate(i: Handle, n: *mut u32) -> bool;
    fn pinyin_get_candidate(i: Handle, index: u32, candidate: *mut Handle) -> bool;
    fn pinyin_get_candidate_string(i: Handle, candidate: Handle, text: *mut Text) -> bool;
    fn pinyin_get_candidate_type(i: Handle, candidate: Handle, kind: *mut u32) -> bool;
    fn pinyin_choose_candidate(i: Handle, offset: usize, candidate: Handle) -> i32;
    fn pinyin_parse_more_full_pinyins(i: Handle, keys: *const c_char) -> usize;
    fn pinyin_parse_more_double_pinyins(i: Handle, keys: *const c_char) -> usize;
    fn pinyin_get_full_pinyin_auxiliary_text(i: Handle, cursor: usize, hint: *mut Text) -> bool;
    fn pinyin_get_double_pinyin_auxiliary_text(i: Handle, cursor: usize, hint: *mut Text) -> bool;
    fn pinyin_begin_add_phrases(ctx: Handle, library: u8) -> Handle;
    fn pinyin_iterator_add_phrase(
        it: Handle,
        word: *const c_char,
        code: *const c_char,
        freq: i32,
    ) -> bool;
    fn pinyin_end_add_phrases(it: Handle);
    fn pinyin_begin_get_phrases(ctx: Handle, library: u32) -> Handle;
    fn pinyin_iterator_has_next_phrase(it: Handle) -> bool;
    fn pinyin_iterator_get_next_phrase(
        it: Handle,
        text: *mut Text,
        code: *mut Text,
        freq: *mut i32,
    ) -> bool;
    fn pinyin_end_get_phrases(it: Handle);
    fn pinyin_lookup_tokens(i: Handle, word: *const c_char, tokens: *mut Tokens) -> bool;
    fn pinyin_token_get_unigram_frequency(i: Handle, token: u32, freq: *mut u32) -> bool;
}

pub(super) fn phrases() -> impl Iterator<Item = (&'static str, String, i32)> {
    include_str!("../../assets/phrases.txt")
        .lines()
        .filter_map(|line| {
            let mut tokens = line.split_whitespace();
            let word = tokens.next()?;
            let mut sounds: Vec<_> = tokens.collect();
            let freq = sounds
                .last()?
                .parse()
                .ok()
                .inspect(|_| {
                    sounds.pop();
                })
                .unwrap_or(30000);
            Some((word, sounds.join("'"), freq))
        })
}

pub(super) fn initial(sound: &str) -> bool {
    matches!(sound, "zh" | "ch" | "sh")
        || sound.len() == 1 && "bpmfdtnlgkhjqxrzcsyw".contains(sound)
}

pub(super) fn offsets(keys: &str, mode: Mode, sounds: &[&str]) -> Option<Vec<usize>> {
    let mut points = vec![0];
    let mut pos = 0;
    for sound in sounds {
        pos += if mode == Mode::Full {
            sound.len()
        } else {
            2 - usize::from(initial(sound))
        };
        while keys.as_bytes().get(pos) == Some(&b'\'') {
            pos += 1;
        }
        points.push(pos);
    }
    (pos == keys.len()).then_some(points)
}

#[derive(Default)]
struct Window {
    limit: usize,
    sentences: Vec<String>,
    prefixes: Vec<(u32, String)>,
}

pub(super) struct Decoder {
    ctx: Handle,
    instance: Handle,
    _user: TempDir,
    windows: HashMap<(String, Mode), Rc<Window>>,
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe {
            pinyin_free_instance(self.instance);
            pinyin_fini(self.ctx);
        }
    }
}

impl Decoder {
    pub fn new() -> Result<Self, String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let path = CString::new(dir.path().as_os_str().as_encoded_bytes()).unwrap();
        let data = c"/usr/lib/x86_64-linux-gnu/libpinyin/data";
        unsafe {
            let ctx = pinyin_init(data.as_ptr(), path.as_ptr());
            if ctx.is_null() {
                return Err("无法打开拼音词库".into());
            }
            pinyin_set_double_pinyin_scheme(ctx, 6); // 小鹤
            pinyin_set_options(ctx, 2 | 8 | 128 | 256);
            let it = pinyin_begin_add_phrases(ctx, 7);
            if !it.is_null() {
                for (word, code, freq) in phrases() {
                    let word = CString::new(word).unwrap();
                    let code = CString::new(code).unwrap();
                    pinyin_iterator_add_phrase(it, word.as_ptr(), code.as_ptr(), freq);
                }
                pinyin_end_add_phrases(it);
            }
            let instance = pinyin_alloc_instance(ctx);
            if instance.is_null() {
                pinyin_fini(ctx);
                return Err("无法初始化拼音引擎".into());
            }
            Ok(Self {
                ctx,
                instance,
                _user: dir,
                windows: HashMap::new(),
            })
        }
    }

    pub fn clear(&mut self) {
        self.windows.clear();
        unsafe {
            pinyin_reset(self.instance);
        }
    }

    pub fn lexicon(&mut self) -> HashMap<String, u32> {
        let mut words = HashMap::<String, u32>::new();
        unsafe {
            let it = pinyin_begin_get_phrases(self.ctx, 1);
            if it.is_null() {
                return words;
            }
            let tokens = g_array_new(0, 0, 4);
            let (mut word, mut code, mut count) = (null_mut(), null_mut(), 0);
            while pinyin_iterator_has_next_phrase(it)
                && pinyin_iterator_get_next_phrase(it, &mut word, &mut code, &mut count)
            {
                let mut freq = 0;
                if !word.is_null()
                    && !code.is_null()
                    && pinyin_lookup_tokens(self.instance, word, tokens)
                    && (*tokens).len > 0
                    && pinyin_token_get_unigram_frequency(self.instance, *(*tokens).data, &mut freq)
                {
                    let sound = CStr::from_ptr(code).to_string_lossy();
                    if freq >= 100 || !sound.contains('\'') {
                        let best = words.entry(sound.into_owned()).or_default();
                        *best = (*best).max(freq);
                    }
                }
                g_free(code.cast());
                g_free(word.cast());
            }
            g_array_free(tokens, 1);
            pinyin_end_get_phrases(it);
        }
        words
    }

    pub fn parse(&mut self, keys: &str, mode: Mode) -> Option<(usize, String)> {
        if keys.is_empty()
            || keys.starts_with('\'')
            || keys.contains("''")
            || !keys.bytes().all(|c| c.is_ascii_lowercase() || c == b'\'')
        {
            return None;
        }
        let s = CString::new(keys).ok()?;
        let i = self.instance;
        unsafe {
            pinyin_reset(i);
            let n = match mode {
                Mode::Full => pinyin_parse_more_full_pinyins(i, s.as_ptr()),
                Mode::Double => pinyin_parse_more_double_pinyins(i, s.as_ptr()),
            };
            if n == 0 || n > keys.len() {
                return None;
            }
            let mut hint = null_mut();
            match mode {
                Mode::Full => pinyin_get_full_pinyin_auxiliary_text(i, n, &mut hint),
                Mode::Double => pinyin_get_double_pinyin_auxiliary_text(i, n, &mut hint),
            };
            if hint.is_null() {
                return None;
            }
            let text = CStr::from_ptr(hint)
                .to_string_lossy()
                .trim_matches([' ', '|'])
                .to_owned();
            g_free(hint.cast());
            (!text.is_empty()).then_some((n, text))
        }
    }

    fn guess(&mut self, offset: usize) -> bool {
        unsafe {
            pinyin_guess_sentence(self.instance)
                && pinyin_guess_candidates(self.instance, offset, 2 | 4 | 8 | 16)
        }
    }

    fn window(&mut self, keys: &str, mode: Mode, limit: usize, parsed: bool) -> Option<Rc<Window>> {
        let key = (keys.to_owned(), mode);
        if let Some(hit) = self.windows.get(&key)
            && hit.limit >= limit
        {
            return Some(hit.clone());
        }
        if !parsed {
            let (n, hint) = self.parse(keys, mode)?;
            if n != keys.len() || hint.split_whitespace().count() > WINDOW {
                return None;
            }
        }
        // A single choice or an interior block needs whole sentences only.
        // At the end of the parse libpinyin returns those without sorting
        // word prefixes. A trailing apostrophe is not a valid boundary.
        let offset = if limit == 1 && !keys.ends_with('\'') {
            keys.len()
        } else {
            0
        };
        // Keep enough prefix choices for a later split of this window.
        let limit = if limit == 20 { 23 } else { limit };
        let window = self.candidates(limit, offset)?;
        if window.sentences.is_empty() {
            return None;
        }
        if self.windows.len() >= 512 {
            self.windows.clear();
        }
        let result = Rc::new(window);
        self.windows.insert(key, result.clone());
        Some(result)
    }

    fn candidates(&mut self, limit: usize, offset: usize) -> Option<Window> {
        if !self.guess(offset) {
            return None;
        }
        let mut window = Window {
            limit,
            ..Window::default()
        };
        let i = self.instance;
        unsafe {
            let mut count = 0;
            pinyin_get_n_candidate(i, &mut count);
            for k in 0..count.min(limit.max(3) as u32) {
                let (mut candidate, mut word, mut kind) = (null_mut(), null_mut(), 0);
                if !pinyin_get_candidate(i, k, &mut candidate)
                    || !pinyin_get_candidate_string(i, candidate, &mut word)
                    || word.is_null()
                {
                    continue;
                }
                // Candidate strings belong to libpinyin until the next parse.
                let text = CStr::from_ptr(word).to_string_lossy().into_owned();
                if window.prefixes.is_empty()
                    && pinyin_get_candidate_type(i, candidate, &mut kind)
                    && kind == 1
                {
                    window.sentences.push(text);
                } else {
                    window.prefixes.push((k, text));
                }
            }
        }
        Some(window)
    }

    pub fn lookup(&mut self, keys: &str, mode: Mode, limit: usize, exact: bool) -> Option<Reading> {
        let (n, hint) = self.parse(keys, mode)?;
        self.reading(keys, mode, limit, exact, (n, hint), true)
    }

    pub fn reading(
        &mut self,
        keys: &str,
        mode: Mode,
        limit: usize,
        exact: bool,
        (n, hint): (usize, String),
        current: bool,
    ) -> Option<Reading> {
        let sounds: Vec<_> = hint.split_whitespace().collect();
        let complete = n == keys.len() && !sounds.iter().any(|s| initial(s));
        if exact && !complete {
            return None;
        }
        let parsed = &keys[..n];
        let (sentences, first) = if !segmented(&sounds) {
            let win = self.window(parsed, mode, limit, current && n == keys.len())?;
            (win.sentences.clone(), win)
        } else {
            self.long(parsed, mode, &sounds, limit)?
        };
        let choices = sentences
            .into_iter()
            .map(|text| Choice::native(text, mode, Span::Parsed(n)))
            .chain(
                first
                    .prefixes
                    .iter()
                    .map(|(k, text)| Choice::native(text.clone(), mode, Span::Native(*k))),
            )
            .take(limit)
            .collect();
        Some(Reading {
            mode,
            n,
            complete,
            hint,
            choices,
        })
    }

    fn long(
        &mut self,
        keys: &str,
        mode: Mode,
        sounds: &[&str],
        limit: usize,
    ) -> Option<(Vec<String>, Rc<Window>)> {
        let points = offsets(keys, mode, sounds)?;
        let cut = |i: usize, j: usize| &keys[points[i]..points[j]];
        let mut result = String::new();
        let mut first = None;
        for start in (0..sounds.len()).step_by(BLOCK) {
            let stop = if start + BLOCK + OVERLAP >= sounds.len() {
                sounds.len()
            } else {
                start + BLOCK
            };
            let mut left = start.saturating_sub(OVERLAP);
            let right = (stop + OVERLAP).min(sounds.len());
            let size = if start == 0 && limit > 1 {
                limit.max(20) + 3
            } else {
                1
            };
            let win = self.window(cut(left, right), mode, size, false);
            if start == 0 {
                first = win.clone();
            }
            let context = tail(&result, OVERLAP);
            let mut variants = win.as_ref().map_or_else(Vec::new, |w| w.sentences.clone());
            if let Some(top) = variants
                .first()
                .filter(|s| s.chars().count() == right - left)
            {
                if variants.iter().any(|s| s.starts_with(context)) {
                    variants.retain(|s| s.starts_with(context));
                } else if top
                    .chars()
                    .skip(1)
                    .take(OVERLAP - 1)
                    .eq(context.chars().skip(1))
                    && let Some(shifted) = self.window(cut(left + 1, right), mode, 1, false)
                {
                    let aligned: Vec<_> = shifted
                        .sentences
                        .iter()
                        .filter(|s| {
                            s.chars().count() == right - left - 1
                                && s.starts_with(tail(context, OVERLAP - 1))
                        })
                        .cloned()
                        .collect();
                    if !aligned.is_empty() {
                        left += 1;
                        variants = aligned;
                    }
                }
            }
            // Native resplitting can change the syllable count. Never cut an unaligned word.
            let mut block: Vec<String> = variants
                .iter()
                .filter(|s| s.chars().count() == right - left)
                .map(|s| s.chars().skip(start - left).take(stop - start).collect())
                .collect();
            if block.is_empty() {
                block = self
                    .window(cut(start, stop), mode, 1, false)?
                    .sentences
                    .clone();
            }
            if stop == sounds.len() {
                block.dedup();
                return Some((
                    block.into_iter().map(|s| result.clone() + &s).collect(),
                    first.unwrap_or_default(),
                ));
            }
            result.push_str(block.first()?);
        }
        None
    }

    pub fn consumed(&mut self, keys: &str, mode: Mode, span: Span) -> Option<usize> {
        let index = match span {
            Span::All => return Some(keys.len()),
            Span::Parsed(n) => return Some(n),
            Span::Native(index) => index,
        };
        let (n, hint) = self.parse(keys, mode)?;
        let sounds: Vec<_> = hint.split_whitespace().collect();
        if segmented(&sounds) {
            let points = offsets(&keys[..n], mode, &sounds)?;
            self.parse(&keys[..points[BLOCK + OVERLAP]], mode)?;
        }
        if !self.guess(0) {
            return None;
        }
        let mut c = null_mut();
        unsafe {
            if !pinyin_get_candidate(self.instance, index, &mut c) {
                return None;
            }
            let mut pos = pinyin_choose_candidate(self.instance, 0, c) as usize;
            if pos == 0 || pos > n {
                return None;
            }
            while keys.as_bytes().get(pos) == Some(&b'\'') {
                pos += 1;
            }
            Some(pos)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_sentences_match_the_full_candidate_list() {
        let mut decoder = Decoder::new().unwrap();
        for (keys, mode) in [
            ("nihao", Mode::Full),
            ("jintianxiawuyoukongm", Mode::Full),
            ("xi'an", Mode::Full),
            ("xi'an'", Mode::Full),
            ("jbtmxxwuyzks", Mode::Double),
            ("jbtmxxwuyzk", Mode::Double),
        ] {
            decoder.clear();
            let sentences = decoder.window(keys, mode, 1, false).unwrap();
            let all = decoder.window(keys, mode, 20, false).unwrap();
            assert_eq!(sentences.sentences, all.sentences, "{keys}");
            assert!(Rc::ptr_eq(
                &all,
                &decoder.window(keys, mode, 1, false).unwrap()
            ));
            assert!(Rc::ptr_eq(
                &all,
                &decoder.window(keys, mode, 23, false).unwrap()
            ));
        }
    }
}
