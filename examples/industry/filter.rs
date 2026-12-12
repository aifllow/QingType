use regex::Regex;
use std::sync::LazyLock;

static EXCLUDED: LazyLock<Regex> = LazyLock::new(|| {
    let rules = include_str!("../words/exclusions.txt")
        .split_whitespace()
        .collect::<Vec<_>>();
    Regex::new(&format!(r"^(?:{})$", rules.join("|"))).unwrap()
});

static CHAT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?x)
    ^(?:[我你您咱俺请]|没[^食]|[一两]个|许多|干嘛|哪里|服用|问题解答|他们|她们|它的|他在|他要|她的|该死|去死|关于|还有|做了|这是|如今|继续|昨天|明天|大家都|如何|这里|好想|能否|是否|现在|目前|真的|一种|看了|为了|很多|吃了|喝了|吃药|怎么|啥子|活腻|来我|去上)
    | [啊啦么吗呢吧呀哦哇嘛哟喔哒哼哎呦嗯呗嘞了的]$
    | 什么|怎么样|怎么办|有点|好不好|自杀$|的症状|能治|骚扰$|已死$|插入阴道|想要|操你|去你妈|狗娘养
    | ^免费|包治|百病不生|不(?:用|需)治疗|在线咨询|六合彩|热线电话|咨询电话|监督电话"
).unwrap()
});

static PLACE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?:[省州县市盟旗镇乡区村屯庄湾港岛礁山岭峰川峡谷河湖海江滩坡沟坝城路街巷里桥站园寺庙塔门关溪泉]|街道|社区|胡同|机场|码头|大道)$"
).unwrap()
});

static CHEMICAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?x) 元素|分子|原子|质子|中子|化学|反应|催化|溶液|溶剂|混合物|化合物|氧化|氢化|同位素|蛋白
    | [醛苯酮烃酯烷炔烯醇胺氨醚酰硫钠硅硼钾锂硝氰氮磷铵氯氟碘溴碳氦氩氘氚铅锌镁镍锰铝铜铁钛铀汞铂钴钙砷]
    | [酸碱盐酚肽酶糖苷胶素剂矿]$"
).unwrap()
});

static MEDIA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"芯片|影片|纪录长片|是以陈涉|^(苏沪嘉|苏嘉湖)小片|电影|动画|名片|爱情片|纪录片|纪实片|照片|明信片|大片|摄影|视频|好聚好散|时光胶囊",
    )
    .unwrap()
});

static LEXICAL_DE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"可的松|强的松|斯的明|阿的平|士的宁|安的列斯|没食子|的同位素|的氧化物|的同系物|的衍生物",
    )
    .unwrap()
});

static PHRASE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?x) 的 | ^(?:
    [在到和跟及而被就但其也吃喝把想给买卖向由看因是与那这该将她他它要让很都请有或对如为去来使从找按能乃下送指些拿带搭帮做患并没以还打乱换坐走扫懂会]
    | 通过|需要|可以|如果|正在|已经|相关|继续|其他|所有|部分|办理|支持|[一二三四五六七八九十两][个杯些碗粒份]
    | 使用|喜欢|进行|多个|各类|属于|包括|提出|造成|然后|针对|引发|开展|不少|关于|怎么|有关|某|不吃|禁止)"
).unwrap()
});

pub fn noun(word: &str) -> bool {
    !PHRASE.is_match(word)
}

pub fn suitable(id: &str, word: &str) -> bool {
    if EXCLUDED.is_match(word) {
        return false;
    }
    if id == "idioms" {
        return word != "严于律已";
    }
    if matches!(id, "chemistry" | "pharmacy")
        && (word.contains('已') || word.contains("乙烯雌酚") || word.contains("醋氨乙酸锌"))
    {
        return false;
    }
    if CHAT.is_match(word)
        || word
            .split_at_checked(word.len() / 2)
            .is_some_and(|(a, b)| a == b)
    {
        return false;
    }
    if matches!(
        id,
        "pharmacy" | "medical" | "places" | "animals" | "chemistry"
    ) && word.contains('的')
        && !LEXICAL_DE.is_match(word)
    {
        return false;
    }
    match id {
        "places" => PLACE.is_match(word) && !word.starts_with('去'),
        "chemistry" => CHEMICAL.is_match(word) && !word.ends_with("市场"),
        "history" => word != "规则已知",
        "automotive" => !word.starts_with("电影"),
        "pharmacy" => !MEDIA.is_match(word),
        "animals" => !word.ends_with("市场") && !word.ends_with("公司"),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_terms_in_context() {
        for (id, keep, drop) in [
            ("pharmacy", "醋酸氢化可的松", "高通骁龙芯片"),
            ("chemistry", "没食子酸", "白癜风的病因"),
            ("medical", "心肌梗死", "免费治疗"),
            ("places", "安的列斯群岛", "澳门特别行政区澳门特别行政区"),
            ("animals", "大熊猫", "可爱的海豹"),
            ("technology", "删除行", "系统对"),
            ("food", "四川火锅", "我火锅"),
        ] {
            assert!(suitable(id, keep));
            assert!(!suitable(id, drop));
        }
        assert!(suitable("idioms", "我行我素"));
        assert!(suitable("idioms", "众矢之的"));
        assert!(!noun("来杯咖啡"));
        assert!(noun("自由现金流"));
    }
}
