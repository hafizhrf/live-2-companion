//! Auto mode: pick Fast (Haiku) or Deep (Opus) per message with a cheap keyword heuristic.
//! Code, errors, file paths, "debug/fix/implement/analyze…" and long questions go Deep; casual
//! chat and quick questions stay Fast. English and Indonesian keywords.

use crate::config::BrainMode;

/// Whole-word (or word-prefix) cues that a message needs the deep model.
const DEEP_WORDS: &[&str] = &[
    // English
    "code", "coding", "function", "class", "script", "regex", "sql", "query", "algorithm", "bug",
    "debug", "error", "exception", "traceback", "stack trace", "panic", "crash", "compile",
    "refactor", "implement", "optimiz", "optimis", "architecture", "explain why", "explain how",
    "why does", "why is", "how does", "analy", "compare", "comparison", "pros and cons", "calculate",
    "math", "equation", "proof", "step by step", "write a", "write me", "draft", "translate this",
    "summarize this", "review", "plan ",
    // Indonesian
    "kode", "fungsi", "skrip", "kenapa", "mengapa", "jelaskan", "jelasin", "buatkan", "bikinin",
    "perbaiki", "benerin", "hitung", "analisis", "analisa", "bandingkan", "rangkum", "terjemahkan",
    "langkah", "rencana", "cara kerja",
];

/// Characters/patterns that look like code or technical content.
const CODE_MARKS: &[&str] = &[
    "```", "`", "=>", "->", "::", "();", "{", "}", "</", "#include", "def ", "fn ", "const ", "let ",
    "import ", "npm ", "pip ", "git ", "cargo ", "C:\\", ":\\", "/usr/", "~/",
];

const FILE_EXTS: &[&str] = &[
    ".rs", ".ts", ".tsx", ".js", ".jsx", ".py", ".json", ".toml", ".yaml", ".yml", ".css", ".html",
    ".java", ".kt", ".go", ".cpp", ".c", ".h", ".cs", ".sql", ".sh", ".ps1", ".log", ".md",
];

/// Messages longer than this (characters) are treated as complex.
const LONG_MESSAGE: usize = 280;

pub fn route(text: &str, has_screenshot: bool) -> BrainMode {
    let lower = text.to_lowercase();
    let deep = text.chars().count() > LONG_MESSAGE
        || CODE_MARKS.iter().any(|m| text.contains(m))
        || FILE_EXTS.iter().any(|ext| has_word_suffix(&lower, ext))
        || DEEP_WORDS.iter().any(|w| contains_word_start(&lower, w))
        || lower.matches('?').count() >= 3
        // A screenshot plus a real question (not just "what's this?") usually means reading
        // code, errors or dense UI.
        || (has_screenshot && text.split_whitespace().count() > 12);
    if deep { BrainMode::Deep } else { BrainMode::Fast }
}

/// `needle` occurs at the start of a word (so "code" matches "codes" but not "barcode").
fn contains_word_start(hay: &str, needle: &str) -> bool {
    hay.match_indices(needle).any(|(i, _)| {
        hay[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric())
    })
}

/// A file-like token ending in `ext` ("main.rs", "config.json,").
fn has_word_suffix(hay: &str, ext: &str) -> bool {
    hay.match_indices(ext).any(|(i, _)| {
        let before_ok = hay[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-');
        let after_ok = hay[i + ext.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric());
        before_ok && after_ok
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use BrainMode::{Deep, Fast};

    #[test]
    fn casual_chat_stays_fast() {
        for msg in ["hi huohuo!", "what's on my screen?", "kamu lagi apa?", "thanks, that helped", "what time is it in Tokyo?"] {
            assert_eq!(route(msg, false), Fast, "{msg}");
        }
        assert_eq!(route("what's this?", true), Fast);
    }

    #[test]
    fn technical_and_complex_go_deep() {
        for msg in [
            "why does my build fail with this error?",
            "can you fix the bug in src/main.rs",
            "explain how async works in Rust",
            "kenapa npm install gagal terus?",
            "tolong jelasin cara kerja hibernate di app ini",
            "what does `let x = 5;` do",
            "bandingkan haiku sama opus dong",
            "open config.json and check the port",
        ] {
            assert_eq!(route(msg, false), Deep, "{msg}");
        }
        assert_eq!(route(&"a".repeat(400), false), Deep);
        assert_eq!(route("look at this and tell me what is wrong with the layout of the settings page here", true), Deep);
    }

    #[test]
    fn word_boundaries() {
        assert_eq!(route("scan the barcode", false), Fast); // not "code"
        assert_eq!(route("my codes are ready", false), Deep); // prefix match is intended
    }
}
