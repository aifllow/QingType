use crate::text::{rx, tail};

fn breaks(s: &str) -> String {
    let commands =
        rx!(r"([。！？：，])[ \t]*((?:另起一|开始下一|开始新的一)[行段]|换行)[ \t]*([。，])[ \t]*");
    let mut out = String::new();
    let mut pos = 0;
    for m in commands.captures_iter(s) {
        let hit = m.get(0).unwrap();
        let left = s[pos..hit.start()].trim_end();
        let right = &s[hit.end()..];
        if left.is_empty()
            || !right.starts_with(char::is_alphanumeric)
            || !m[2].starts_with("另起") && (!matches!(&m[1], "。" | "！" | "？") || &m[3] != "。")
            || rx!(
                r"(不|别|不要|不能|不想|可以|需要|希望|我想|建议|请|说|比如|叫|指令|功能|输入|写|按|是)(再|继续|手动|自动)?$"
            )
            .is_match(tail(left, 8))
            || rx!(r"^(是|的|这个(词|功能|操作|指令)|这两个字|这句话|表示|意思|指的是|怎么|有什么|能不能用|换行|另起)")
                .is_match(right)
        {
            continue;
        }
        out.push_str(left);
        if &m[1] != "，" {
            out.push_str(&m[1]);
        }
        out.push_str(if m[2].ends_with('段') { "\n\n" } else { "\n" });
        pos = hit.end();
    }
    out.push_str(&s[pos..]);
    out
}

fn marker() -> &'static regex::Regex {
    rx!(
        r"(^|[，,。；;：:！？])[ \t]*(第([一二三四五六七八九十]{1,3}|[1-9][0-9]?)([点步项条]?))[ \t]*[、，,。:：][ \t]*"
    )
}

pub(super) fn body(s: &str) -> &str {
    if s.starts_with('第')
        && let Some(label) = marker().find(s)
        && label.start() == 0
    {
        &s[label.end()..]
    } else {
        s
    }
}

fn outline(s: &str) -> Option<String> {
    const NUMERALS: [&str; 10] = ["一", "二", "三", "四", "五", "六", "七", "八", "九", "十"];
    let labels: Vec<_> = marker().captures_iter(s).take(11).collect();
    if !(2..=10).contains(&labels.len()) {
        return None;
    }
    let mut out = String::with_capacity(s.len() + labels.len());
    for (i, label) in labels.iter().enumerate() {
        let ordered = &label[3] == NUMERALS[i] || label[3].parse().ok() == Some(i + 1);
        if !ordered || label[4] != labels[0][4] {
            return None;
        }
        let end = labels
            .get(i + 1)
            .map_or(s.len(), |m| m.get(0).unwrap().start());
        let item = s[label.get(0)?.end()..end].trim();
        if !item.contains(char::is_alphanumeric) {
            return None;
        }
        if i == 0 {
            out.push_str(s[..label.get(1)?.start()].trim_end());
        }
        if !out.is_empty() {
            out.push_str(match &label[1] {
                "，" | "," if i == 0 => "：",
                "，" | "," => "。",
                mark => mark,
            });
            out.push('\n');
        }
        out.push_str(&label[2]);
        out.push('，');
        out.push_str(item);
    }
    Some(out)
}

pub(super) fn arrange(s: String) -> String {
    if s.contains('\n') {
        return s;
    }
    let s = if s.contains("另起") || s.contains("换行") || s.contains("开始") {
        breaks(&s)
    } else {
        s
    };
    if !s.contains('第') {
        return s;
    }
    if !s.contains('\n') {
        return outline(&s).unwrap_or(s);
    }
    s.split('\n')
        .map(|line| outline(line).unwrap_or_else(|| line.to_owned()))
        .collect::<Vec<_>>()
        .join("\n")
}
