//! 黑盒验证 EasyPub 式附加分章表达式：主规则之外的行首切点、合并去重与报错。
//! 所有正文均为自造样本，不依赖本地 reference。
use novel_genius_core::{
    chapter::{split, split_with_additional, Book},
    Error,
};

/// EasyPub 预定义标题对应的附加表达式示例。
const EASYPUB: &str = r"^\s*(简介|序言|序[1-9]|序曲|后记|尾声|前言|自序|附录)";

fn check_round_trip(text: &str, book: &Book<'_>) {
    let mut rest = text;
    for chapter in &book.chapters {
        rest = rest.strip_prefix(chapter.heading.unwrap_or("")).unwrap();
        rest = rest.strip_prefix(chapter.body).unwrap();
    }
    assert!(rest.is_empty());
}

fn titles<'a>(book: &'a Book<'_>) -> Vec<&'a str> {
    book.chapters.iter().map(|c| c.title.as_str()).collect()
}

fn assert_same_book(a: &Book<'_>, b: &Book<'_>) {
    assert_eq!(a.title, b.title);
    assert_eq!(a.author, b.author);
    assert_eq!(a.chapters.len(), b.chapters.len());
    for (x, y) in a.chapters.iter().zip(&b.chapters) {
        assert_eq!(x.title, y.title);
        assert_eq!(x.heading, y.heading);
        assert_eq!(x.body, y.body);
    }
}

#[test]
fn additional_splits_indented_preface_and_epilogue() {
    let text = "开篇的话\n　序言 关于本书\n正文第一段。\n第1章 起风了\n正文提到序言与后记。\n　后记：写在最后\n感谢阅读。\n";
    // 默认规则保护缩进的带名“序言/后记”，不切分。
    let plain = split(text, "书", None, None).unwrap();
    assert_eq!(titles(&plain), ["序", "第1章 起风了"]);

    let book = split_with_additional(text, "书", None, None, Some(EASYPUB)).unwrap();
    assert_eq!(
        titles(&book),
        ["序", "序言 关于本书", "第1章 起风了", "后记：写在最后"]
    );
    let c = &book.chapters;
    assert_eq!(c[0].heading, None);
    assert_eq!(c[0].body, "开篇的话\n");
    assert_eq!(c[1].heading, Some("　序言 关于本书\n"));
    assert_eq!(c[1].body, "正文第一段。\n");
    // 行中提及关键词不切分，附加表达式只在行首命中。
    assert_eq!(c[2].body, "正文提到序言与后记。\n");
    assert_eq!(c[3].heading, Some("　后记：写在最后\n"));
    assert_eq!(c[3].body, "感谢阅读。\n");
    check_round_trip(text, &book);
}

#[test]
fn easypub_expression_adds_kinds_the_defaults_ignore() {
    let text =
        "简介\n本书简介。\n序2\n第二个序。\n序曲\n音乐的序。\n自序\n作者自述。\n第1章 正文\n故事。\n";
    let plain = split(text, "书", None, None).unwrap();
    assert_eq!(titles(&plain), ["序", "第1章 正文"]);

    let book = split_with_additional(text, "书", None, None, Some(EASYPUB)).unwrap();
    assert_eq!(titles(&book), ["简介", "序2", "序曲", "自序", "第1章 正文"]);
    assert!(book.chapters.iter().all(|c| c.heading.is_some()));
    let bodies: Vec<&str> = book.chapters.iter().map(|c| c.body).collect();
    assert_eq!(
        bodies,
        [
            "本书简介。\n",
            "第二个序。\n",
            "音乐的序。\n",
            "作者自述。\n",
            "故事。\n"
        ]
    );
    check_round_trip(text, &book);
}

#[test]
fn shared_hits_merge_into_one_split_point() {
    // “序言/后记”整行本身就是默认切点，附加表达式重复命中不得产生空章。
    let text = "序言\n开场。\n谈序言\n第1章\n内容。\n后记\n收尾。\n";
    let book = split_with_additional(text, "书", None, None, Some(r"^\s*(序言|后记)")).unwrap();
    assert_eq!(titles(&book), ["序言", "第1章", "后记"]);
    assert_eq!(book.chapters[0].body, "开场。\n谈序言\n");
    assert_eq!(book.chapters[1].body, "内容。\n");
    assert_eq!(book.chapters[2].body, "收尾。\n");
    check_round_trip(text, &book);

    // 自定义主规则与附加表达式命中同一行，同样只切一次。
    let text = "序言\n甲\n";
    let book = split_with_additional(text, "书", None, Some("序言"), Some("序言")).unwrap();
    assert_eq!(titles(&book), ["序言"]);
    assert_eq!(book.chapters[0].body, "甲\n");
    check_round_trip(text, &book);
}

#[test]
fn additional_unions_with_custom_main_pattern() {
    let text = "@开篇\n甲\n序言\n乙\n";
    // 自定义规则替代默认规则后，“序言”只能靠附加表达式切分。
    let plain = split(text, "书", None, Some("@")).unwrap();
    assert_eq!(titles(&plain), ["@开篇"]);
    let book = split_with_additional(text, "书", None, Some("@"), Some(r"^\s*序言")).unwrap();
    assert_eq!(titles(&book), ["@开篇", "序言"]);
    assert_eq!(book.chapters[0].body, "甲\n");
    assert_eq!(book.chapters[1].body, "乙\n");
    check_round_trip(text, &book);
}

#[test]
fn none_or_empty_additional_equals_split() {
    let cases = [
        (
            "开篇的话\n　序言 关于本书\n第1章 起风了\n　后记：写在最后\n感谢阅读。\n",
            None,
        ),
        ("\n引言\n第1章\n末行", None),
        ("  @开篇。 \n第1章\n　#结束\n", Some("#|@")),
    ];
    for (text, pattern) in cases {
        let expected = split(text, "书", Some("作者"), pattern).unwrap();
        for additional in [None, Some("")] {
            let book =
                split_with_additional(text, "书", Some("作者"), pattern, additional).unwrap();
            assert_same_book(&expected, &book);
        }
    }
}

#[test]
fn invalid_additional_reports_book_error() {
    for (bad, hint) in [
        ("[", "编译失败"),
        ("(序言)?", "空串"),
        ("序言|", "空串"),
        ("^\\s*", "空串"),
    ] {
        let err = split_with_additional("内容", "书", None, None, Some(bad)).unwrap_err();
        assert!(
            matches!(&err, Error::Book(msg) if msg.contains("附加") && msg.contains(hint)),
            "期望附加正则的 Book 错误（{hint}）: {err:?}"
        );
    }
    // 主规则为自定义时同样校验附加表达式。
    assert!(split_with_additional("内容", "书", None, Some("@"), Some("[")).is_err());
    // 空串不编译、不报错，等同 split。
    assert!(split_with_additional("内容", "书", None, None, Some("")).is_ok());
}
