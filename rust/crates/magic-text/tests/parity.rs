//! 固化 golden 断言：输入 → 期望输出来自 app/textmatch.py（真实 Python 实现）。
//! 这些值已通过 rust/parity/run_parity.py 跨语言对拍验证（1423 用例全一致）。
//! 本文件让 cargo test 在不启动 Python 的情况下也能守住行为一致性。

use magic_text::{clean_title, local_hit, loose_title_hit, looks_like_release, match_score, normalize, query_variants};

fn vecs(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

#[test]
fn normalize_parity() {
    assert_eq!(normalize("ABC"), "abc");
    assert_eq!(normalize("A"), "a");
    assert_eq!(normalize("Re：Zero"), "rezero");
    assert_eq!(normalize("中文 空格"), "中文空格");
    assert_eq!(normalize("\u{200b}零\u{200f}宽\u{feff}"), "零宽");
    assert_eq!(normalize(""), "");
    assert_eq!(normalize("HELLO-WORLD_测试"), "helloworld测试");
    assert_eq!(normalize("Кириллица"), ""); // 西里尔字母被过滤
    assert_eq!(normalize("１２３"), ""); // 全角数字不在 [0-9]，被 NOISE 过滤（Python 实测）
}

#[test]
fn clean_title_parity() {
    assert_eq!(clean_title("\u{200b}- 完 "), "完");
    assert_eq!(clean_title("  2. 剧场版《亲爱好朋友》：说明"), "剧场版《亲爱好朋友》：说明");
    assert_eq!(clean_title("  番名：实况主的逃脱游戏  "), "实况主的逃脱游戏");
    assert_eq!(clean_title("2.5次元的诱惑"), "2.5次元的诱惑");
}

#[test]
fn query_variants_parity() {
    let v = query_variants("电影名《分裂》主演：詹姆斯·麦卡沃伊", 6);
    assert_eq!(v[0], "分裂");
    assert!(v[0].chars().count() < v[1].chars().count());

    let v = query_variants("租借女友 s1-6", 6);
    assert_eq!(v[0], "租借女友");

    let v = query_variants("Re：Zero s4 part2", 6);
    assert_eq!(v[0], "Re：Zero");

    let v = query_variants("间谍过家家 第二季", 6);
    assert_eq!(v[0], "间谍过家家");

    assert_eq!(query_variants("更衣人偶坠入爱河", 6), vecs(&["更衣人偶坠入爱河"]));

    let v = query_variants("Inside...#VinlandSAGA#冰海战记", 6);
    assert_eq!(v[0], "冰海战记");
    assert!(v.iter().any(|x| x == "VinlandSAGA"));

    assert_eq!(query_variants("2.5次元的诱惑", 6)[0], "2.5次元的诱惑");
    assert_eq!(query_variants("22/7那一天的她们", 6)[0], "22/7那一天的她们");

    // limit=1 只返回第一条
    assert_eq!(query_variants("租借女友 s1-6", 1).len(), 1);
}

#[test]
fn looks_like_release_parity() {
    assert!(looks_like_release("My DressUp Darling KKTV AAC2 0 -BlackTV"));
    assert!(looks_like_release("1080p HEVC"));
    assert!(looks_like_release("[组名] 作品名"));
    assert!(!looks_like_release("葬送的芙莉莲"));
    assert!(!looks_like_release(""));
}

#[test]
fn match_score_parity() {
    assert!(match_score("葬送的芙莉莲 第二季", "葬送的芙莉莲") >= 0.85);
    assert!(match_score("完全不相干的作品", "不存在的番剧") < 0.55);
    assert_eq!(match_score("间谍过家家", "间谍过家家"), 1.0);
    assert_eq!(match_score("", "abc"), 0.0);
    // SequenceMatcher 分支：无包含关系，靠 ratio + dice
    let s = match_score("会长是女仆大人", "会长大人是女仆");
    assert!(s > 0.0 && s < 1.0, "score={}", s);
}

#[test]
fn loose_title_hit_parity() {
    let hay = normalize("[SAIO-Raws] 会长是女仆大人Kaichou wa Maid-sama! [BD 1920x1080 HEVC-10bit OPUS]");
    assert!(loose_title_hit("会长大人是女仆", &hay));
    assert!(!loose_title_hit("nana", &normalize("Melody Marks Loves When People Watch Her")));
    assert!(!loose_title_hit("安娜", &normalize("安娜2022 全6集 简繁英字幕")));
    assert!(!loose_title_hit("女朋友的朋友", &normalize("我的女友的妹妹的朋友")));
    assert!(!loose_title_hit("魔法少女奈叶vivid", &normalize("魔法少女奈叶vividstrike")));
}

#[test]
fn local_hit_parity() {
    assert!(!local_hit("somehaystack", &vecs(&["ab"])));
    assert!(local_hit("xx目标作品xx", &vecs(&["目标作品"])));
    assert!(!local_hit("", &vecs(&["abc"])));
}
