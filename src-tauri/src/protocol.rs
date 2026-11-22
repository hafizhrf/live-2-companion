//! Streaming parser for the companion's output protocol (see resources/persona.md):
//!
//! ```text
//! @mood curious
//! EN: Ooh, a Rust compile error!
//! JP: あ、Rustのコンパイルエラーだ！
//! @detail
//! <markdown, shown in the detail window, never spoken>
//! ```
//!
//! Text arrives as arbitrary token chunks; pieces are emitted once a line is complete.
//! The parser is forgiving: plain lines are treated as subtitles (at most a few, then the rest
//! is considered detail), and a code fence always switches to detail.

use serde::Serialize;

/// How many untagged lines may be spoken before the rest is treated as detail.
const MAX_PLAIN_SPOKEN_LINES: usize = 2;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Piece {
    Mood { mood: String },
    Motion { motion: String },
    /// One spoken segment: English subtitle + optional Japanese voice line.
    Say { en: String, jp: Option<String> },
    /// One line of markdown detail (including its trailing newline).
    Detail { line: String },
    /// `@pause 0.8`: a beat of silence before the next line (seconds, 0.1–5).
    Pause { secs: f32 },
    /// `@game hideseek` / `@game countdown 10`: a mini-game the widget runs on its own (exact
    /// timing, no tokens) once the lines before it are spoken.
    Game { name: String, arg: Option<String> },
}

/// Longest `@pause` honoured (seconds).
const MAX_PAUSE: f32 = 5.0;

#[derive(Default)]
pub struct Parser {
    buf: String,
    in_detail: bool,
    pending_en: Option<String>,
    plain_lines: usize,
    /// Anything emitted yet (a fence before that wraps the whole reply, not code).
    started: bool,
    /// Inside a ``` fence that wraps the whole reply (the model copied the persona's example).
    wrapped: bool,
    /// Inside a real code fence within the detail section.
    inner_fence: bool,
}

impl Parser {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Feed a chunk of streamed text; returns pieces for every line completed by it.
    pub fn push(&mut self, chunk: &str) -> Vec<Piece> {
        self.buf.push_str(chunk);
        let mut out = Vec::new();
        while let Some(pos) = self.buf.find('\n') {
            let line: String = self.buf.drain(..=pos).collect();
            self.line(line.trim_end_matches(['\n', '\r']), &mut out);
        }
        out
    }

    /// End of one streamed text block (more may follow after a tool call): terminate a partial
    /// line so it does not merge with the next block. A pending `EN:` keeps waiting for its `JP:`.
    pub fn end_line(&mut self) -> Vec<Piece> {
        if self.buf.is_empty() {
            return Vec::new();
        }
        self.push("\n")
    }

    /// End of a text block/turn: flush the unterminated line and any pending subtitle.
    pub fn finish(&mut self) -> Vec<Piece> {
        let mut out = Vec::new();
        if !self.buf.is_empty() {
            let line = std::mem::take(&mut self.buf);
            self.line(line.trim_end_matches('\r'), &mut out);
        }
        self.flush_en(&mut out);
        out
    }

    fn flush_en(&mut self, out: &mut Vec<Piece>) {
        if let Some(en) = self.pending_en.take() {
            out.push(Piece::Say { en, jp: None });
        }
    }

    fn line(&mut self, raw: &str, out: &mut Vec<Piece>) {
        let line = raw.trim();
        let fence = line.starts_with("```");
        if self.in_detail {
            if self.wrapped && fence {
                if self.inner_fence {
                    self.inner_fence = false;
                } else if line == "```" {
                    self.wrapped = false; // closes the wrapper: not part of the detail
                    return;
                } else {
                    self.inner_fence = true;
                }
            }
            out.push(Piece::Detail { line: format!("{raw}\n") });
            return;
        }
        if line.is_empty() {
            return;
        }
        // The model copied the persona's example and fenced the whole reply: drop the wrapper.
        if fence && !self.started && !self.wrapped {
            self.wrapped = true;
            return;
        }
        if fence && self.wrapped && line == "```" {
            self.wrapped = false;
            return;
        }
        self.started = true;
        if let Some(rest) = strip_tag(line, "@detail") {
            self.flush_en(out);
            self.in_detail = true;
            if !rest.is_empty() {
                out.push(Piece::Detail { line: format!("{rest}\n") });
            }
        } else if let Some(mood) = strip_tag(line, "@mood") {
            out.push(Piece::Mood { mood: mood.to_ascii_lowercase() });
        } else if let Some(motion) = strip_tag(line, "@motion") {
            out.push(Piece::Motion { motion: motion.to_string() });
        } else if let Some(secs) = strip_tag(line, "@pause") {
            self.flush_en(out);
            let secs = secs.trim_end_matches('s').trim().parse::<f32>().unwrap_or(1.0);
            if secs.is_finite() && secs > 0.0 {
                out.push(Piece::Pause { secs: secs.clamp(0.1, MAX_PAUSE) });
            }
        } else if let Some(game) = strip_tag(line, "@game") {
            self.flush_en(out);
            let mut parts = game.split_whitespace();
            if let Some(name) = parts.next() {
                let arg = parts.next().map(str::to_string);
                out.push(Piece::Game { name: name.to_ascii_lowercase(), arg });
            }
        } else if let Some(en) = strip_prefix_ci(line, "EN:") {
            self.flush_en(out);
            self.pending_en = Some(en.to_string());
        } else if let Some(jp) = strip_prefix_ci(line, "JP:") {
            let en = self.pending_en.take().unwrap_or_default();
            out.push(Piece::Say { en, jp: Some(jp.to_string()) });
        } else if line.starts_with("```") || self.plain_lines >= MAX_PLAIN_SPOKEN_LINES {
            // The model ignored the protocol: don't read essays or code aloud.
            self.flush_en(out);
            self.in_detail = true;
            out.push(Piece::Detail { line: format!("{raw}\n") });
        } else {
            self.flush_en(out);
            self.plain_lines += 1;
            out.push(Piece::Say { en: line.to_string(), jp: None });
        }
    }
}

/// `@tag value` (case-insensitive tag) → `value`.
fn strip_tag<'a>(line: &'a str, tag: &str) -> Option<&'a str> {
    let head = line.get(..tag.len())?;
    if !head.eq_ignore_ascii_case(tag) {
        return None;
    }
    let rest = &line[tag.len()..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t', ':']) {
        return None; // e.g. "@details" is not "@detail"
    }
    Some(rest.trim_start_matches(':').trim())
}

fn strip_prefix_ci<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    let head = line.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| line[prefix.len()..].trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn say(en: &str, jp: Option<&str>) -> Piece {
        Piece::Say { en: en.into(), jp: jp.map(Into::into) }
    }

    fn run(chunks: &[&str]) -> Vec<Piece> {
        let mut p = Parser::default();
        let mut out: Vec<Piece> = chunks.iter().flat_map(|c| p.push(c)).collect();
        out.extend(p.finish());
        out
    }

    #[test]
    fn full_protocol_split_across_chunks() {
        let out = run(&["@mo", "od curious\nEN: Ooh, a ", "Rust error!\nJP: あ、エラー", "だ！\n@detail\n", "```rs\nlet x;\n```"]);
        assert_eq!(
            out,
            vec![
                Piece::Mood { mood: "curious".into() },
                say("Ooh, a Rust error!", Some("あ、エラーだ！")),
                Piece::Detail { line: "```rs\n".into() },
                Piece::Detail { line: "let x;\n".into() },
                Piece::Detail { line: "```\n".into() },
            ]
        );
    }

    #[test]
    fn en_without_jp_is_flushed() {
        let out = run(&["EN: one\nEN: two\n@detail\nmore"]);
        assert_eq!(
            out,
            vec![say("one", None), say("two", None), Piece::Detail { line: "more\n".into() }]
        );
    }

    #[test]
    fn untagged_text_falls_back_to_subtitles_then_detail() {
        let out = run(&["Hello!\nSecond line.\nThird line is detail.\n"]);
        assert_eq!(
            out,
            vec![
                say("Hello!", None),
                say("Second line.", None),
                Piece::Detail { line: "Third line is detail.\n".into() },
            ]
        );
    }

    #[test]
    fn code_fence_switches_to_detail() {
        let out = run(&["Sure.\n```\ncode\n```\n"]);
        assert_eq!(out[0], say("Sure.", None));
        assert!(matches!(out[1], Piece::Detail { .. }));
        assert_eq!(out.len(), 4);
    }

    #[test]
    fn tags_are_case_insensitive_and_exact() {
        let out = run(&["@MOOD Happy\n@details nope\n"]);
        assert_eq!(out[0], Piece::Mood { mood: "happy".into() });
        assert_eq!(out[1], say("@details nope", None));
    }

    #[test]
    fn fence_wrapping_the_whole_reply_is_ignored() {
        let out = run(&["```
@mood happy
EN: Hi!
JP: やあ！
@detail
- one
```rs
let x;
```
```
"]);
        assert_eq!(
            out,
            vec![
                Piece::Mood { mood: "happy".into() },
                say("Hi!", Some("やあ！")),
                Piece::Detail { line: "- one
".into() },
                Piece::Detail { line: "```rs
".into() },
                Piece::Detail { line: "let x;
".into() },
                Piece::Detail { line: "```
".into() },
            ]
        );
        let out = run(&["```text
@mood happy
EN: Hi!
JP: やあ！
```
"]);
        assert_eq!(out, vec![Piece::Mood { mood: "happy".into() }, say("Hi!", Some("やあ！"))]);
    }

    #[test]
    fn mood_can_change_between_lines() {
        let out = run(&["@mood scared
EN: A ghost!
JP: お化け！
@mood happy
EN: Oh, it's you.
JP: あ、あなたか。
"]);
        assert_eq!(
            out,
            vec![
                Piece::Mood { mood: "scared".into() },
                say("A ghost!", Some("お化け！")),
                Piece::Mood { mood: "happy".into() },
                say("Oh, it's you.", Some("あ、あなたか。")),
            ]
        );
    }

    #[test]
    fn pauses_and_games() {
        let out = run(&["EN: Hmm…\nJP: うーん…\n@pause 0.8\nEN: Ready?\n@pause 99\n@pause nope\n@game Countdown 10\n@game\n"]);
        assert_eq!(
            out,
            vec![
                say("Hmm…", Some("うーん…")),
                Piece::Pause { secs: 0.8 },
                say("Ready?", None),
                Piece::Pause { secs: 5.0 },
                Piece::Pause { secs: 1.0 },
                Piece::Game { name: "countdown".into(), arg: Some("10".into()) },
            ]
        );
    }

    #[test]
    fn jp_without_en() {
        assert_eq!(run(&["JP: こんにちは\n"]), vec![say("", Some("こんにちは"))]);
    }
}
