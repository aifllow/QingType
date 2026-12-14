use std::hash::{BuildHasher, RandomState};

#[derive(Clone, Copy)]
struct Row {
    start: u32,
    next: u32,
    key: u8,
    value: u8,
    weight: u8,
}

impl Row {
    fn key(self, data: &str) -> &str {
        let i = self.start as usize;
        &data[i..i + self.key as usize]
    }
    fn value(self, data: &str) -> &str {
        if self.value == 0 {
            return self.key(data);
        }
        let i = self.start as usize + self.key as usize;
        &data[i..i + self.value as usize]
    }
}

#[derive(Default)]
pub(crate) struct Table {
    data: String,
    rows: Vec<Row>,
    buckets: Vec<u32>,
    hash: RandomState,
}

impl Table {
    pub fn push(&mut self, key: &str, value: &str, weight: u8) {
        debug_assert!(self.buckets.is_empty());
        let value = if key == value { "" } else { value };
        self.rows.push(Row {
            start: self.data.len().try_into().unwrap(),
            next: u32::MAX,
            key: key.len().try_into().unwrap(),
            value: value.len().try_into().unwrap(),
            weight,
        });
        self.data.push_str(key);
        self.data.push_str(value);
    }

    pub(super) fn index_sorted(&mut self) {
        self.rows
            .sort_unstable_by(|a, b| a.key(&self.data).cmp(b.key(&self.data)));
        self.index();
    }

    pub(super) fn with_prefix(&self, prefix: &str) -> impl Iterator<Item = &str> {
        let start = self.rows.partition_point(|r| r.key(&self.data) < prefix);
        self.rows[start..]
            .iter()
            .map(|r| r.key(&self.data))
            .take_while(move |s| s.starts_with(prefix))
    }

    pub fn index(&mut self) {
        self.buckets = vec![u32::MAX; self.rows.len().next_power_of_two()];
        for (i, row) in self.rows.iter_mut().enumerate() {
            let slot = self.hash.hash_one(row.key(&self.data)) as usize & (self.buckets.len() - 1);
            row.next = std::mem::replace(&mut self.buckets[slot], i as u32);
        }
    }

    pub fn unique(&self) -> bool {
        self.rows
            .iter()
            .all(|r| self.matches(r.key(&self.data)).nth(1).is_none())
    }
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    fn matches(&self, key: &str) -> impl Iterator<Item = Row> + Clone {
        let slot = self.hash.hash_one(key) as usize & self.buckets.len().saturating_sub(1);
        let mut i = self.buckets.get(slot).copied().unwrap_or(u32::MAX);
        std::iter::from_fn(move || {
            let &row = self.rows.get(i as usize)?;
            i = row.next;
            Some(row)
        })
        .filter(move |r| r.key(&self.data) == key)
    }
    pub fn get(&self, key: &str) -> Option<(&str, u8)> {
        self.matches(key)
            .next()
            .map(|r| (r.value(&self.data), r.weight))
    }
    pub fn stored_key(&self, key: &str) -> Option<&str> {
        self.matches(key).next().map(|r| r.key(&self.data))
    }
    pub fn contains(&self, key: &str) -> bool {
        self.matches(key).next().is_some()
    }
    pub fn values(&self, key: &str) -> impl Iterator<Item = &str> + Clone {
        self.matches(key).map(|r| r.value(&self.data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sorted_prefix_preserves_full_lookups() {
        let mut t = Table::default();
        for s in ["some", "cat", "car", "care", "and"] {
            t.push(s, s, 1);
        }
        t.index_sorted();
        assert_eq!(
            t.with_prefix("ca").collect::<Vec<_>>(),
            ["car", "care", "cat"]
        );
        assert_eq!(t.get("some"), Some(("some", 1)));
        assert!(t.with_prefix("x").next().is_none());
    }

    #[test]
    fn compact_index_preserves_text_case_and_weights() {
        let mut t = Table::default();
        assert_eq!(t.get(""), None);
        t.push("zhong", "中", 2);
        t.push("zhong", "重", 3);
        t.push("github", "GitHub", 120);
        t.push("book", "book", 1);
        for i in 0..5000 {
            t.push(&i.to_string(), "词", 5);
        }
        t.index();
        assert!(!t.unique());
        assert_eq!(t.get("github"), Some(("GitHub", 120)));
        assert_eq!(t.get("book"), Some(("book", 1)));
        assert_eq!(t.stored_key("github"), Some("github"));
        let mut words = t.values("zhong").collect::<Vec<_>>();
        words.sort_unstable();
        assert_eq!(words, ["中", "重"]);
        for i in 0..5000 {
            assert_eq!(t.get(&i.to_string()), Some(("词", 5)))
        }
        assert_eq!(t.get("5000"), None);
    }
}
