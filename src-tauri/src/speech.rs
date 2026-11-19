//! Turns a `JP:` line into text the Japanese TTS can read smoothly.
//!
//! The persona already asks for speakable Japanese, but models slip: version numbers
//! (`v24.12.0`), English product names, URLs and markdown leak in. The engine splits sentences
//! on "." and reads Latin letters one by one, so those come out choppy. This is the safety net:
//! dots inside numbers become 点, versions get バージョン, well-known names get katakana, URLs
//! become リンク and code/markdown symbols are dropped.

use regex::{Captures, Regex};
use std::sync::LazyLock;

/// Common names the reader would otherwise spell letter by letter. Matched case-insensitively
/// as whole words; longer entries first so "node.js" wins over "node".
const READINGS: &[(&str, &str)] = &[
    ("node.js", "ノードジェイエス"),
    ("next.js", "ネクストジェイエス"),
    ("vs code", "ブイエスコード"),
    ("vscode", "ブイエスコード"),
    ("javascript", "ジャバスクリプト"),
    ("typescript", "タイプスクリプト"),
    ("powershell", "パワーシェル"),
    ("python", "パイソン"),
    ("github", "ギットハブ"),
    ("windows", "ウィンドウズ"),
    ("chrome", "クローム"),
    ("discord", "ディスコード"),
    ("youtube", "ユーチューブ"),
    ("spotify", "スポティファイ"),
    ("steam", "スチーム"),
    ("nvidia", "エヌビディア"),
    ("claude", "クロード"),
    ("huohuo", "フォフォ"),
    ("linux", "リナックス"),
    ("docker", "ドッカー"),
    ("rust", "ラスト"),
    ("java", "ジャバ"),
    ("node", "ノード"),
    ("json", "ジェイソン"),
    ("html", "エイチティーエムエル"),
    ("css", "シーエスエス"),
    ("npm", "エヌピーエム"),
    ("pnpm", "ピーエヌピーエム"),
    ("git", "ギット"),
    ("wi-fi", "ワイファイ"),
    ("wifi", "ワイファイ"),
    ("cpu", "シーピーユー"),
    ("gpu", "ジーピーユー"),
    ("ram", "ラム"),
    ("ssd", "エスエスディー"),
    ("usb", "ユーエスビー"),
    ("api", "エーピーアイ"),
    ("app", "アプリ"),
    ("ai", "エーアイ"),
    ("pc", "ピーシー"),
    ("ok", "オーケー"),
    ("mac", "マック"),
];

static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(?:https?://|www\.)\S+").unwrap());
static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`[^`]*`").unwrap());
/// Roleplay actions / stage directions: *blushes*, （顔を隠す）, (smiles), [whispers].
static ACTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\*[^*]*\*|＊[^＊]*＊|（[^）]*）|\([^)]*\)|\[[^\]]*\]|【[^】]*】").unwrap());
/// v24.12.0 / ver 3.1 / version 2 → バージョン… (`\b` is Unicode-aware and Japanese counts
/// as a word character, so ASCII boundaries are spelled out).
static VERSION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(^|[^A-Za-z])(?:version|ver\.?|v)\s*(\d+(?:\.\d+)*)").unwrap());
static NUMBER_DOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d)\.(\d)").unwrap());
static RANGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d)\s*[~〜\-–]\s*(\d)").unwrap());
static WORD_DOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([A-Za-z0-9])\.([A-Za-z])").unwrap());
static READING: LazyLock<Regex> = LazyLock::new(|| {
    let words: Vec<String> = READINGS.iter().map(|(w, _)| regex::escape(w)).collect();
    // Not right after a dot either: "config.json" is a file name, split at the dot first.
    Regex::new(&format!(r"(?i)(^|[^A-Za-z0-9.])({})([^A-Za-z0-9.]|\.[^A-Za-z]|\.?$)", words.join("|"))).unwrap()
});
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

/// Replace known names; repeated because adjacent words share the boundary character.
fn readings(text: &str) -> String {
    let mut s = text.to_string();
    loop {
        let next = READING
            .replace_all(&s, |c: &Captures| {
                let word = c[2].to_ascii_lowercase();
                let reading = READINGS.iter().find(|(w, _)| *w == word).map_or(&c[2], |(_, r)| *r);
                format!("{}{}{}", &c[1], reading, &c[3])
            })
            .into_owned();
        if next == s {
            return s;
        }
        s = next;
    }
}

pub fn speakable_ja(text: &str) -> String {
    let mut s = ACTION.replace_all(text, " ").into_owned(); // actions are shown, never spoken
    s = CODE.replace_all(&s, " ").into_owned();
    s = URL.replace_all(&s, "リンク").into_owned();
    s = VERSION
        .replace_all(&s, |c: &Captures| format!("{}バージョン{}", &c[1], c[2].replace('.', "点")))
        .into_owned();
    // 3.5 → 3点5 (repeat: "1.2.3" overlaps).
    while NUMBER_DOT.is_match(&s) {
        s = NUMBER_DOT.replace_all(&s, "${1}点${2}").into_owned();
    }
    s = RANGE.replace_all(&s, "${1}から${2}").into_owned();
    // Dotted names first (node.js), then split other dotted words (file.txt → file ドット txt, no
    // sentence break on the dot), then the remaining names.
    s = readings(&s);
    s = WORD_DOT.replace_all(&s, "$1 ドット $2").into_owned();
    s = readings(&s);

    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '%' | '％' => out.push_str("パーセント"),
            '&' | '＆' => out.push_str("アンド"),
            '+' | '＋' => out.push_str("プラス"),
            '@' | '＠' => out.push_str("アット"),
            '/' | '\\' | '|' => out.push('、'),
            '*' | '_' | '#' | '`' | '~' | '^' | '<' | '>' | '{' | '}' | '[' | ']' | '(' | ')' | '"' | '=' => {
                out.push(' ')
            }
            _ => out.push(ch),
        }
    }
    SPACES.replace_all(out.trim(), " ").into_owned()
}

#[cfg(test)]
mod tests {
    use super::speakable_ja;

    #[test]
    fn versions_and_decimals_have_no_dots() {
        assert_eq!(speakable_ja("v24.12.0です。"), "バージョン24点12点0です。");
        assert_eq!(speakable_ja("Node.jsのバージョンは24.12.0です"), "ノードジェイエスのバージョンは24点12点0です");
        assert_eq!(speakable_ja("1.2.3"), "1点2点3");
        assert_eq!(speakable_ja("ver 3.1"), "バージョン3点1");
    }

    #[test]
    fn names_symbols_and_links() {
        assert_eq!(speakable_ja("GPUは80%です"), "ジーピーユーは80パーセントです");
        assert_eq!(speakable_ja("詳しくは https://example.com/a?b=1 を見て"), "詳しくは リンク を見て");
        assert_eq!(speakable_ja("`npm install` を実行"), "を実行");
        assert_eq!(speakable_ja("config.jsonを開きます"), "config ドット ジェイソンを開きます");
        assert_eq!(speakable_ja("3~5分"), "3から5分");
    }

    #[test]
    fn roleplay_actions_are_not_spoken() {
        assert_eq!(speakable_ja("え、えっ！*顔を尻尾で隠す* おやすみなさい"), "え、えっ！ おやすみなさい");
        assert_eq!(speakable_ja("（照れながら）おやすみ"), "おやすみ");
        assert_eq!(speakable_ja("*blushes* おやすみ (smiles)"), "おやすみ");
        assert_eq!(speakable_ja("*全部アクション*"), "");
    }

    #[test]
    fn plain_japanese_is_untouched() {
        let line = "はい、ここにいます！手伝えることがあれば言ってください。";
        assert_eq!(speakable_ja(line), line);
    }
}
