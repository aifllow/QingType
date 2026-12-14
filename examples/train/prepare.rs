use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs, io,
    path::Path,
};

pub(super) fn pinyin(sound: &str) -> String {
    let sound = sound.replace(['ü', 'ǖ', 'ǘ', 'ǚ', 'ǜ'], "v");
    glib::normalize(sound, glib::NormalizeMode::Default)
        .chars()
        .filter(|c| c.is_ascii_lowercase() || *c == ' ')
        .collect()
}

pub fn phrases(
    root: &Path,
    corpus: &str,
    blocked: &str,
    limit: usize,
    mut output: impl io::Write,
) -> io::Result<()> {
    let mut readings: HashMap<String, (u32, String)> = HashMap::new();
    for file in ["zi", "jichu"] {
        let raw = fs::read_to_string(root.join(format!("{file}.dict.yaml")))?;
        for line in raw.lines() {
            let mut fields = line.split('\t');
            let (Some(word), Some(sound), Some(freq)) =
                (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let Ok(weight) = freq.parse::<u32>() else {
                continue;
            };
            if word.is_empty() || word.len() > 12 || word.len() != word.chars().count() * 3 {
                continue;
            }
            if weight > readings.get(word).map_or(0, |(freq, _)| *freq) {
                let key = pinyin(sound);
                if key.split_whitespace().count() == word.len() / 3 {
                    readings.insert(word.to_owned(), (weight, key));
                }
            }
        }
    }
    let mut exclude: HashSet<_> = blocked.lines().map(str::to_owned).collect();
    if exclude.iter().any(|d| {
        d.len() != 64
            || !d
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    }) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "排除表应为每行一个小写 SHA-256",
        ));
    }
    let hash = |s: &str| {
        glib::compute_checksum_for_string(glib::ChecksumType::Sha256, s)
            .unwrap()
            .to_string()
    };
    for line in [
        include_str!("../phrases.tsv"),
        include_str!("../quality/general.tsv"),
        include_str!("../quality/short.tsv"),
        include_str!("../quality/ready/full.tsv"),
        include_str!("../quality/ready/daily.tsv"),
        include_str!("../quality/ready/initials.tsv"),
        include_str!("../quality/ready/typo.tsv"),
        include_str!("../quality/ready/xiaohe.tsv"),
        include_str!("../quality/ready/key-errors.tsv"),
        include_str!("../quality/ready/messages.tsv"),
    ]
    .into_iter()
    .flat_map(str::lines)
    {
        exclude.insert(hash(line.rsplit_once('\t').unwrap().1));
    }
    let mut records = BTreeMap::new();
    for line in corpus.lines() {
        let mut fields = line.split('\t');
        let (Some(id), Some("cmn"), Some(text)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let text = text.trim_end_matches(['。', '！', '？', '!', '?']);
        if !(12..=3 * limit).contains(&text.len())
            || !text.chars().all(|c| ('一'..='鿿').contains(&c))
            || exclude.contains(&hash(text))
        {
            continue;
        }
        let mut rest = text;
        let mut keys = Vec::new();
        while !rest.is_empty() {
            let Some((len, sound)) = (1..=(rest.len() / 3).min(4))
                .rev()
                .find_map(|n| readings.get(&rest[..3 * n]).map(|(_, s)| (n, s)))
            else {
                break;
            };
            keys.push(sound.as_str());
            rest = &rest[len * 3..];
        }
        if rest.is_empty() {
            records.entry(text).or_insert((id, keys.join(" ")));
        }
    }
    for (word, (id, keys)) in records {
        writeln!(output, "{word}\t{keys}\t{id}")?;
    }
    Ok(())
}

#[test]
fn training_excludes_both_fixture_formats_and_respects_length() {
    let dir = tempfile::tempdir().unwrap();
    let short = "今天下午我们去公园看荷花";
    let long = "今天下午我们一起去公园看荷花好吗";
    let corpus = format!(
        "1\tcmn\t我还没收到退款。\n2\tcmn\t麻烦先帮我确认一下送货地址\n3\tcmn\t{short}\n4\tcmn\t{long}\n5\tcmn\t{long}呀"
    );
    let chars: String = corpus
        .chars()
        .filter(|c| ('一'..='鿿').contains(c))
        .map(|c| format!("{c}\ta\t1\n"))
        .collect();
    fs::write(dir.path().join("zi.dict.yaml"), chars).unwrap();
    fs::write(dir.path().join("jichu.dict.yaml"), "").unwrap();
    for limit in [12, super::student::MAX] {
        let mut output = Vec::new();
        phrases(dir.path(), &corpus, "", limit, &mut output).unwrap();
        let data = String::from_utf8(output).unwrap();
        let mut words: Vec<_> = data
            .lines()
            .map(|row| row.split_once('\t').unwrap().0)
            .collect();
        words.sort_by_key(|s| s.len());
        assert_eq!(
            words,
            if limit == 12 {
                vec![short]
            } else {
                vec![short, long]
            }
        );
    }
}
