use crate::config::resolve_portable_root;
use crate::models::{NarrationTone, StylePreset, TranslationStyleConfig};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_REPEAT: usize = 6;

#[derive(Debug, Clone, Copy)]
pub struct CensorshipStage {
    pub max_tokens: usize,
    pub stream: bool,
}

pub const BYPASS_STAGES: [CensorshipStage; 5] = [
    CensorshipStage {
        max_tokens: 65535,
        stream: true,
    },
    CensorshipStage {
        max_tokens: 8191,
        stream: false,
    },
    CensorshipStage {
        max_tokens: 1024,
        stream: false,
    },
    CensorshipStage {
        max_tokens: 128,
        stream: false,
    },
    CensorshipStage {
        max_tokens: 16,
        stream: false,
    },
];

// --- 1. Bijective Base-52 ID Encoding / Decoding ---

#[allow(dead_code)]
pub fn encode_id(n: usize) -> String {
    if n < 26 {
        return ((b'A' + n as u8) as char).to_string();
    }
    if n < 52 {
        return ((b'a' + (n - 26) as u8) as char).to_string();
    }
    if n < 2756 {
        let e = n - 52;
        return format!("{}{}", encode_id(e / 52), encode_id(e % 52));
    }
    let e = n - 2756;
    format!("{}{}", encode_id(e / 2704), encode_id((e % 2704) + 52))
}

fn decode_base52_char(b: u8) -> Option<usize> {
    match b {
        b'A'..=b'Z' => Some((b - b'A') as usize),
        b'a'..=b'z' => Some((b - b'a') as usize + 26),
        _ => None,
    }
}

pub fn decode_id(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    if bytes.is_empty() || bytes.len() > 6 {
        return None;
    }
    let mut t = decode_base52_char(bytes[0])?;
    for &b in &bytes[1..] {
        let v = decode_base52_char(b)?;
        t = (t + 1).checked_mul(52)?.checked_add(v)?;
    }
    Some(t)
}

// --- 2. Script-Weighted Token Estimation ---

pub fn estimate_tokens(s: &str) -> f64 {
    if s.is_empty() {
        return 0.0;
    }
    let utf16_len = s.encode_utf16().count() as f64;
    let double_newlines = s.matches("\n\n").count() as f64;
    let mut spaces = 0.0_f64;
    let mut latin = 0.0_f64;
    let mut cyrillic = 0.0_f64;
    let mut kana = 0.0_f64;
    let mut han = 0.0_f64;
    let mut hangul = 0.0_f64;
    let mut arabic = 0.0_f64;
    let mut devanagari = 0.0_f64;
    let mut thai = 0.0_f64;
    let mut hebrew = 0.0_f64;
    let mut greek = 0.0_f64;
    let mut tamil = 0.0_f64;
    let mut bengali = 0.0_f64;
    let mut armenian = 0.0_f64;

    for ch in s.chars() {
        let u = ch as u32;
        if ch == ' ' {
            spaces += 1.0;
        } else if ch.is_ascii_alphabetic()
            || matches!(u, 0x00C0..=0x00D6 | 0x00D8..=0x00F6 | 0x00F8..=0x024F | 0x1E00..=0x1EFF | 0x2C60..=0x2C7F)
        {
            latin += 1.0;
        } else if matches!(u, 0x0400..=0x052F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F) {
            cyrillic += 1.0;
        } else if matches!(u, 0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF65..=0xFF9F) {
            kana += 1.0;
        } else if matches!(u, 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF | 0x20000..=0x2CEAF)
        {
            han += 1.0;
        } else if matches!(u, 0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xD7B0..=0xD7FF)
        {
            hangul += 1.0;
        } else if matches!(u, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF) {
            arabic += 1.0;
        } else if matches!(u, 0x0900..=0x097F) {
            devanagari += 1.0;
        } else if matches!(u, 0x0E00..=0x0E7F) {
            thai += 1.0;
        } else if matches!(u, 0x0590..=0x05FF) {
            hebrew += 1.0;
        } else if matches!(u, 0x0370..=0x03FF | 0x1F00..=0x1FFF) {
            greek += 1.0;
        } else if matches!(u, 0x0B80..=0x0BFF) {
            tamil += 1.0;
        } else if matches!(u, 0x0980..=0x09FF) {
            bengali += 1.0;
        } else if matches!(u, 0x0530..=0x058F) {
            armenian += 1.0;
        }
    }

    let raw = utf16_len
        - double_newlines * 1.0
        - spaces * 1.0
        - latin * 0.805
        - cyrillic * 0.746
        - kana * 0.495
        - han * 0.333
        - hangul * 0.257
        - arabic * 0.635
        - devanagari * 0.666
        - thai * 0.645
        - hebrew * 0.484
        - greek * 0.575
        - tamil * 0.739
        - bengali * 0.723
        - armenian * 0.407;
    raw.max(0.0)
}

pub fn line_tokens(line: &str) -> f64 {
    if line.trim().is_empty() {
        0.0
    } else {
        estimate_tokens(line) + 10.0
    }
}

// --- 3. Path-Compressed Skip Array Dynamic Chunking ---

#[derive(Debug, Clone)]
pub struct SkipArray {
    next: Vec<usize>,
}

impl SkipArray {
    pub fn new(len: usize) -> Self {
        Self {
            next: (0..len).collect(),
        }
    }

    pub fn mark_done(&mut self, idx: usize) {
        if idx < self.next.len() && self.next[idx] == idx {
            self.next[idx] = idx + 1;
        }
    }

    pub fn find_next(&mut self, start: usize) -> usize {
        let n = self.next.len();
        let mut root = start.min(n);
        while root < n && self.next[root] != root {
            root = self.next[root];
        }
        let mut cur = start.min(n);
        while cur < root {
            let nxt = self.next[cur];
            self.next[cur] = root;
            cur = nxt;
        }
        root
    }

    pub fn first_pending(&mut self) -> Option<usize> {
        let idx = self.find_next(0);
        (idx < self.next.len()).then_some(idx)
    }

    pub fn is_all_done(&mut self) -> bool {
        self.first_pending().is_none()
    }

    pub fn build_chunk(&mut self, lines: &[String], max_tokens: usize) -> Vec<(usize, String)> {
        self.build_chunk_filtered(lines, max_tokens, |_| true)
    }

    pub fn build_chunk_filtered(
        &mut self,
        lines: &[String],
        max_tokens: usize,
        predicate: impl Fn(usize) -> bool,
    ) -> Vec<(usize, String)> {
        let expansion = 1.6_f64;
        let max_tok = (max_tokens.max(1)) as f64;
        let mut acc = 0.0_f64;
        let mut chunk = Vec::new();
        let mut cursor = self.find_next(0);

        while cursor < lines.len() && cursor < self.next.len() {
            if predicate(cursor) {
                let t = line_tokens(&lines[cursor]);
                if !chunk.is_empty() && (acc + t) * expansion > max_tok {
                    break;
                }
                acc += t;
                chunk.push((cursor, lines[cursor].clone()));
            }
            cursor = self.find_next(cursor + 1);
        }
        chunk
    }
}

// --- 4. Prompt Builder & Assistant Prefill ---

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptMessage {
    pub role: String, // "system" | "user" | "assistant"
    pub content: String,
}

pub fn should_use_prefill(model_id: &str, thinking_level: Option<&str>) -> bool {
    let has_explicit_thinking = thinking_level
        .map(|s| {
            let t = s.trim();
            !t.is_empty() && !t.eq_ignore_ascii_case("default")
        })
        .unwrap_or(false);
    if has_explicit_thinking {
        return false;
    }
    let lower = model_id.to_ascii_lowercase();
    lower.starts_with("gemini-3-flash")
        || lower.starts_with("gemini-3.1-flash")
        || lower.starts_with("gemma")
}

pub fn build_style_instructions(style: &TranslationStyleConfig) -> String {
    let mut parts: Vec<String> = Vec::new();

    if style.preset != StylePreset::Custom {
        let tone_rule = match style.narration_tone {
            NarrationTone::Plain => {
                "- Narration tone (해라체): Use plain literary endings (~다, ~는다, ~었다) for all narration."
            }
            NarrationTone::Polite => {
                "- Narration tone (해요체): Use warm polite endings (~해요, ~했어요) for all narration."
            }
            NarrationTone::Formal => {
                "- Narration tone (하십시오체): Use formal polite endings (~합니다, ~했습니다) for all narration."
            }
        };
        parts.push(tone_rule.to_string());

        let preset_rule = match style.preset {
            StylePreset::Standard => {
                "- Prose style (표준 소설체): Balanced, natural Korean novel prose."
            }
            StylePreset::LightNovel => {
                "- Prose style (웹소설체): Brisk pacing and lively, expressive character dialogue."
            }
            StylePreset::Literary => {
                "- Prose style (문학체): Refined vocabulary with lyrical imagery and emotional nuance."
            }
            StylePreset::Literal => {
                "- Prose style (직역체): Closely preserve source sentence structure and detail in pure Korean."
            }
            StylePreset::Custom => "",
        };
        if !preset_rule.is_empty() {
            parts.push(preset_rule.to_string());
        }
    }

    if style.convert_quotes {
        parts.push(
            "- Quotes: Convert 「...」 dialogue to \"...\" and 『...』 inner thoughts to '...'."
                .to_string(),
        );
    } else {
        parts.push("- Quotes: Preserve original 「...」 and 『...』 brackets verbatim.".to_string());
    }

    let custom = style.custom_style_note.trim();
    if !custom.is_empty() {
        parts.push(format!("- Additional style instructions:\n{custom}"));
    }

    parts.join("\n")
}

pub fn apply_quote_style(text: &str, convert_quotes: bool) -> String {
    if convert_quotes {
        text.replace(['「', '」'], "\"").replace(['『', '』'], "'")
    } else {
        text.to_string()
    }
}

pub fn format_glossary_note(
    glossary: &[&crate::models::GlossaryEntry],
    extra_note: &str,
) -> String {
    let mut lines: Vec<String> = Vec::new();
    for entry in glossary {
        let src = entry.source_jp.trim();
        let dst = entry.target_ko.trim();
        if src.is_empty() || dst.is_empty() {
            continue;
        }
        let note = entry.note.trim();
        if note.is_empty() {
            lines.push(format!("{src} -> {dst} ({})", entry.category.label()));
        } else {
            lines.push(format!(
                "{src} -> {dst} ({} · {note})",
                entry.category.label()
            ));
        }
    }
    let extra = extra_note.trim();
    if !extra.is_empty() {
        lines.push(extra.to_string());
    }
    lines.join("\n")
}

pub fn build_translation_prompt(
    user_note: &str,
    style: &TranslationStyleConfig,
    context_pairs: &[(String, String)],
    batch_lines: &[String],
    lookahead_lines: &[String],
    use_prefill: bool,
) -> (Vec<PromptMessage>, usize) {
    let g = context_pairs.len();
    let trimmed_note = user_note.trim();
    let note_block = if trimmed_note.is_empty() {
        String::new()
    } else {
        format!("\n[Glossary & Notes]\n{trimmed_note}")
    };
    let ref_note = if !lookahead_lines.is_empty() || (!use_prefill && g > 0) {
        " Reference sections (<main id=\"이전문맥\">, <main id=\"후속원문\">) are context only; never translate or output them."
    } else {
        ""
    };
    let style_instructions = build_style_instructions(style);

    let system_content = format!(
        "You are a commercial Korean webnovel/light-novel JP->KR translator. Translate into natural, publication-grade Korean fiction.\n\
[Rules]\n\
1. Pure Korean & No Furigana/Duplicates: Leave no Japanese kana, kanji, or ruby in the output. Treat source parenthesized furigana 漢字(かな) as reading hints only—output ONE natural Korean term; never emit parenthetical glosses or dual translations like 직역(의역), 단어(원문), or A(B) unless the source had non-furigana explanatory parentheses.\n\
2. Natural Prose: Avoid stiff translationese (~기에, ~인 것이다, ~것이니), mechanical 〜ている→~하고 있었다, redundant 그/그녀/그것, and word repetition. Localize idioms (適当に→편하게/대충, 首を傾げる→고개를 갸웃하다, 息を呑む→숨을 삼키다), SFX (ドキドキ→두근두근, ぎゅっと→꽉), and everyday terms (コンビニ→편의점, バイト→알바, 部活→동아리). Keep Japanese culture and currency (엔).\n\
3. Numbers, Honorifics & Names: Use Arabic digits for volumes/chapters/grades/floors/time (4권, 6층, 15분, 2학년 3반) and Korean words for prose counts/amounts (오천 엔, 한 번, 두 사람). Space before 씨·군·선배 (센다이 씨, 타나카 군); attach 쨩 directly (유이쨩). Prefer common Korean subculture spellings for Japanese proper nouns (else phonetic Japanese) and Korean Hanja readings for Chinese names.\n\
4. Narration vs Dialogue: Keep narration (outside quotes) strictly in the configured narration tone; never mix casual ~어/~야 or awkward ~군 into narration. Judge dialogue register strictly from Japanese verb endings (ignoring honorifics like ~씨): plain form -> 반말 (~어/아/야/잖아, 나); です/ます -> 존댓말 (~요/습니다, 저). Keep each speaker's voice consistent.\n\
5. Format: Input <main id=\"원문\"> holds <p id=\"N\"> lines.{ref_note} Output ONLY <main id=\"번역\">...</main>, starting immediately with <main id=\"번역\"> and ending with </main>, with exact 1:1 <p id=\"N\"> tags (never merge/split/skip) and preserved inline HTML tags.\n\
[Style]\n\
{style_instructions}{note_block}"
    );

    let lookahead_block = if lookahead_lines.is_empty() {
        String::new()
    } else {
        let body: Vec<String> = lookahead_lines
            .iter()
            .map(|l| format!("<p>{l}</p>"))
            .collect();
        format!("\n<main id=\"후속원문\">\n{}\n</main>", body.join("\n"))
    };

    let mut messages = vec![PromptMessage {
        role: "system".to_string(),
        content: system_content,
    }];

    if use_prefill {
        let mut orig_slot = String::new();
        let mut ctx_trans_block = String::new();
        for (idx, (ctx_orig, ctx_trans)) in context_pairs.iter().enumerate() {
            let id = idx + 1;
            orig_slot.push_str(&format!("<p id=\"{id}\">{ctx_orig}</p>\n"));
            ctx_trans_block.push_str(&format!("<p id=\"{id}\">{ctx_trans}</p>\n"));
        }
        for (offset, line) in batch_lines.iter().enumerate() {
            let id = g + offset + 1;
            orig_slot.push_str(&format!("<p id=\"{id}\">{line}</p>\n"));
        }
        let orig_slot_trimmed = orig_slot.trim_end_matches('\n');
        messages.push(PromptMessage {
            role: "user".to_string(),
            content: format!("<main id=\"원문\">\n{orig_slot_trimmed}\n</main>{lookahead_block}"),
        });
        messages.push(PromptMessage {
            role: "assistant".to_string(),
            content: format!("<main id=\"번역\">\n{ctx_trans_block}"),
        });
        (messages, g)
    } else {
        let prev_block = if context_pairs.is_empty() {
            String::new()
        } else {
            let body: Vec<String> = context_pairs
                .iter()
                .map(|(ctx_orig, ctx_trans)| format!("<p>{ctx_orig} => {ctx_trans}</p>"))
                .collect();
            format!("<main id=\"이전문맥\">\n{}\n</main>\n", body.join("\n"))
        };
        let mut orig_slot = String::new();
        for (offset, line) in batch_lines.iter().enumerate() {
            let id = offset + 1;
            orig_slot.push_str(&format!("<p id=\"{id}\">{line}</p>\n"));
        }
        let orig_slot_trimmed = orig_slot.trim_end_matches('\n');
        messages.push(PromptMessage {
            role: "user".to_string(),
            content: format!(
                "{prev_block}<main id=\"원문\">\n{orig_slot_trimmed}\n</main>{lookahead_block}"
            ),
        });
        (messages, 0)
    }
}

// --- 5. Streaming Line Parser ---

fn main_open_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)<main\s+id=["']([^"']*)["']>(.*)"#).expect("valid main_open_re")
    })
}

fn p_line_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?is)<p(?:\s+id=["']([A-Za-z0-9]+)["'])?>(.*)"#).expect("valid p_line_re")
    })
}

fn p_strip_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)</?p(?:\s[^>]*)?>").expect("valid p_strip_re"))
}

fn main_strip_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)</?main(?:\s[^>]*)?>").expect("valid main_strip_re"))
}

fn split_compact_xml_lines(line: &str) -> Vec<String> {
    let lower = line.to_ascii_lowercase();
    if !lower.contains("</p>") {
        return vec![line.to_string()];
    }
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut search = 0usize;
    while let Some(rel) = lower[search..].find("</p>") {
        let close_end = search + rel + 4;
        let rest_trimmed = line[close_end..].trim_start();
        let rest_low = rest_trimmed.to_ascii_lowercase();
        if rest_low.starts_with("<p>") || rest_low.starts_with("<p ") {
            let ws_len = line[close_end..].len() - rest_trimmed.len();
            parts.push(line[start..close_end].to_string());
            start = close_end + ws_len;
            search = start;
        } else {
            search = close_end;
        }
    }
    if start < line.len() {
        parts.push(line[start..].to_string());
    }
    if parts.is_empty() {
        vec![line.to_string()]
    } else {
        parts
    }
}

fn has_closing_p(s: &str) -> bool {
    s.to_ascii_lowercase().contains("</p>")
}

fn starts_tag_boundary(trimmed: &str) -> bool {
    let low = trimmed.to_ascii_lowercase();
    low.starts_with("<p>")
        || low.starts_with("<p ")
        || low.starts_with("<main")
        || low.starts_with("</main")
        || low.starts_with("<hr")
}

fn parse_line_id(id_str: &str) -> Option<usize> {
    if !id_str.is_empty() && id_str.bytes().all(|b| b.is_ascii_digit()) {
        id_str.parse::<usize>().ok().and_then(|n| n.checked_sub(1))
    } else {
        decode_id(id_str)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamLineEvent {
    Translated {
        rel_idx: Option<usize>,
        text: String,
    },
    ChapterSeparator,
}

fn contains_hangul(s: &str) -> bool {
    s.chars()
        .any(|c| matches!(c as u32, 0xAC00..=0xD7AF | 0x3130..=0x318F))
}

#[derive(Debug)]
pub struct XmlLineStreamParser {
    line_buf: String,
    pending_p: Option<String>,
    in_section: Option<String>,
    orig_section_is_korean: bool,
    pending_orig_events: Vec<StreamLineEvent>,
    context_count: usize,
    stopped: bool,
}

impl XmlLineStreamParser {
    pub fn new(context_count: usize) -> Self {
        Self {
            line_buf: String::new(),
            pending_p: None,
            in_section: None,
            orig_section_is_korean: false,
            pending_orig_events: Vec::new(),
            context_count,
            stopped: false,
        }
    }

    pub fn feed_chunk(&mut self, delta: &str) -> Vec<StreamLineEvent> {
        let mut events = Vec::new();
        if self.stopped {
            return events;
        }
        self.line_buf.push_str(delta);
        while let Some(nl_pos) = self.line_buf.find('\n') {
            let raw_line = self.line_buf[..nl_pos].trim_end_matches('\r').to_string();
            self.line_buf.drain(..=nl_pos);

            for seg in split_compact_xml_lines(&raw_line) {
                let trimmed = seg.trim();

                if self.pending_p.is_some() {
                    if trimmed.is_empty() {
                        continue;
                    }
                    if starts_tag_boundary(trimmed) {
                        let prev = self.pending_p.take().unwrap_or_default();
                        for ev in self.process_line(&prev) {
                            let is_sep = matches!(ev, StreamLineEvent::ChapterSeparator);
                            events.push(ev);
                            if is_sep {
                                self.stopped = true;
                                break;
                            }
                        }
                        if self.stopped {
                            break;
                        }
                        // Fall through to handle `trimmed` normally
                    } else {
                        if let Some(buf) = self.pending_p.as_mut() {
                            buf.push(' ');
                            buf.push_str(trimmed);
                        }
                        let is_closed = self
                            .pending_p
                            .as_deref()
                            .is_some_and(has_closing_p);
                        if is_closed {
                            let completed = self.pending_p.take().unwrap_or_default();
                            for ev in self.process_line(&completed) {
                                let is_sep = matches!(ev, StreamLineEvent::ChapterSeparator);
                                events.push(ev);
                                if is_sep {
                                    self.stopped = true;
                                    break;
                                }
                            }
                            if self.stopped {
                                break;
                            }
                        }
                        continue;
                    }
                }

                if trimmed.is_empty() {
                    continue;
                }
                if p_line_re().is_match(trimmed)
                    && !has_closing_p(trimmed)
                    && !trimmed.to_ascii_lowercase().contains("</main>")
                    && !trimmed.to_ascii_lowercase().contains("<hr")
                {
                    self.pending_p = Some(trimmed.to_string());
                    continue;
                }

                for ev in self.process_line(trimmed) {
                    let is_sep = matches!(ev, StreamLineEvent::ChapterSeparator);
                    events.push(ev);
                    if is_sep {
                        self.stopped = true;
                        break;
                    }
                }
                if self.stopped {
                    break;
                }
            }
            if self.stopped {
                break;
            }
        }
        events
    }

    pub fn finish(&mut self) -> Vec<StreamLineEvent> {
        let pending = self.pending_p.take();
        let rem_buf = std::mem::take(&mut self.line_buf);
        if self.stopped {
            return Vec::new();
        }
        let rem_trimmed = rem_buf.trim();
        let combined = match (pending, rem_trimmed.is_empty()) {
            (Some(mut p), false) => {
                p.push(' ');
                p.push_str(rem_trimmed);
                p
            }
            (Some(p), true) => p,
            (None, false) => rem_trimmed.to_string(),
            (None, true) => return Vec::new(),
        };
        if !has_closing_p(&combined) {
            return Vec::new();
        }
        self.process_line(&combined)
    }

    fn emit_orig_section_event(&mut self, ev: StreamLineEvent) -> Vec<StreamLineEvent> {
        if matches!(ev, StreamLineEvent::ChapterSeparator) {
            self.pending_orig_events.clear();
            return vec![ev];
        }
        if self.orig_section_is_korean {
            return vec![ev];
        }
        let has_kr = match &ev {
            StreamLineEvent::Translated { text, .. } => contains_hangul(text),
            StreamLineEvent::ChapterSeparator => false,
        };
        if has_kr {
            self.orig_section_is_korean = true;
            let mut out = std::mem::take(&mut self.pending_orig_events);
            out.push(ev);
            out
        } else {
            self.pending_orig_events.push(ev);
            Vec::new()
        }
    }

    fn process_line(&mut self, raw_line: &str) -> Vec<StreamLineEvent> {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        if trimmed.contains("<hr id=\"ChapterSeparator\"")
            || trimmed.contains("<hr id='ChapterSeparator'")
        {
            return vec![StreamLineEvent::ChapterSeparator];
        }
        let lower = trimmed.to_ascii_lowercase();
        let ends_main = lower.contains("</main>");
        let has_p_tag = lower.contains("<p>") || lower.contains("<p ");
        if ends_main && !has_p_tag && !main_open_re().is_match(trimmed) {
            self.in_section = None;
            self.orig_section_is_korean = false;
            self.pending_orig_events.clear();
            return Vec::new();
        }
        let stripped = if ends_main {
            main_strip_re().replace_all(trimmed, "")
        } else {
            std::borrow::Cow::Borrowed(trimmed)
        };
        let work_line = stripped.trim();

        let res = if let Some(caps) = main_open_re().captures(trimmed) {
            let sec_id = caps.get(1).map(|m| m.as_str()).unwrap_or("").to_string();
            let rest_raw = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            let rest_clean = main_strip_re().replace_all(rest_raw, "");
            let rest = rest_clean.trim();
            self.in_section = Some(sec_id);
            self.orig_section_is_korean = false;
            self.pending_orig_events.clear();
            if rest.is_empty()
                || matches!(self.in_section.as_deref(), Some("후속원문" | "이전문맥"))
            {
                Vec::new()
            } else if self.in_section.as_deref() == Some("원문") {
                self.extract_p_line(rest)
                    .map(|ev| self.emit_orig_section_event(ev))
                    .unwrap_or_default()
            } else {
                self.extract_p_line(rest).into_iter().collect()
            }
        } else if matches!(self.in_section.as_deref(), Some("후속원문" | "이전문맥")) {
            Vec::new()
        } else if self.in_section.as_deref() == Some("원문") {
            self.extract_p_line(work_line)
                .map(|ev| self.emit_orig_section_event(ev))
                .unwrap_or_default()
        } else {
            self.extract_p_line(work_line).into_iter().collect()
        };
        if ends_main {
            self.in_section = None;
            self.orig_section_is_korean = false;
            self.pending_orig_events.clear();
        }
        res
    }

    fn extract_p_line(&self, line: &str) -> Option<StreamLineEvent> {
        let caps = p_line_re().captures(line)?;
        let raw_id = caps.get(1).map(|m| m.as_str());
        let body = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        let without_p = p_strip_re().replace_all(body, "");
        let cleaned = main_strip_re().replace_all(&without_p, "").trim().to_string();

        if let Some(id_str) = raw_id {
            if let Some(decoded) = parse_line_id(id_str) {
                if decoded < self.context_count {
                    // Echoed context line
                    return None;
                }
                return Some(StreamLineEvent::Translated {
                    rel_idx: Some(decoded - self.context_count),
                    text: cleaned,
                });
            }
        }
        Some(StreamLineEvent::Translated {
            rel_idx: None,
            text: cleaned,
        })
    }
}

// --- 6. Repetition Compression Preprocessor ---

const KANA_PAIRS: [(&str, char); 20] = [
    ("あぁ", 'あ'),
    ("いぃ", 'い'),
    ("うぅ", 'う'),
    ("えぇ", 'え'),
    ("おぉ", 'お'),
    ("かヵ", 'か'),
    ("けヶ", 'け'),
    ("つっ", 'つ'),
    ("やゃ", 'や'),
    ("ゆゅ", 'ゆ'),
    ("よょ", 'よ'),
    ("わゎ", 'わ'),
    ("アァ", 'ア'),
    ("イィ", 'イ'),
    ("ウゥ", 'ウ'),
    ("エェ", 'エ'),
    ("オォ", 'オ'),
    ("ツッ", 'ツ'),
    ("ヤャ", 'ヤ'),
    ("ワヮ", 'ワ'),
];

const EXTRA_SMALL_PAIRS: [(&str, char); 4] = [
    ("カヵヶ", 'カ'),
    ("ユュ", 'ユ'),
    ("ヨョ", 'ヨ'),
    ("ンん", 'ん'),
];

fn canonical_kana_for_pair(ch: char) -> Option<(usize, char)> {
    for (idx, &(chars, canon)) in KANA_PAIRS.iter().enumerate() {
        if chars.contains(ch) {
            return Some((idx, canon));
        }
    }
    for (offset, &(chars, canon)) in EXTRA_SMALL_PAIRS.iter().enumerate() {
        if chars.contains(ch) {
            return Some((KANA_PAIRS.len() + offset, canon));
        }
    }
    None
}

pub fn compress_repetition(input: &str) -> String {
    if input.chars().count() <= MAX_REPEAT {
        return input.to_string();
    }

    // Pass 1: Compress Japanese small/large kana runs (> MAX_REPEAT -> 6x canonical kana)
    let chars: Vec<char> = input.chars().collect();
    let mut pass1 = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        if let Some((pair_idx, canon)) = canonical_kana_for_pair(chars[i]) {
            let mut j = i + 1;
            while j < chars.len() {
                if let Some((next_idx, _)) = canonical_kana_for_pair(chars[j]) {
                    if next_idx == pair_idx {
                        j += 1;
                        continue;
                    }
                }
                break;
            }
            let run_len = j - i;
            if run_len > MAX_REPEAT {
                for _ in 0..MAX_REPEAT {
                    pass1.push(canon);
                }
            } else {
                pass1.extend_from_slice(&chars[i..j]);
            }
            i = j;
        } else {
            pass1.push(chars[i]);
            i += 1;
        }
    }

    // Pass 2: General non-whitespace substring runs (period 1..=24, count > MAX_REPEAT -> 6x)
    let mut out = Vec::with_capacity(pass1.len());
    let mut pos = 0;
    while pos < pass1.len() {
        let mut compressed = false;
        let max_period = ((pass1.len() - pos) / (MAX_REPEAT + 1)).min(24);
        for period in 1..=max_period {
            let unit = &pass1[pos..pos + period];
            if unit.iter().all(|c| c.is_whitespace()) {
                continue;
            }
            let mut reps = 1usize;
            while pos + (reps + 1) * period <= pass1.len()
                && &pass1[pos + reps * period..pos + (reps + 1) * period] == unit
            {
                reps += 1;
            }
            if reps > MAX_REPEAT {
                for _ in 0..MAX_REPEAT {
                    out.extend_from_slice(unit);
                }
                pos += reps * period;
                compressed = true;
                break;
            }
        }
        if !compressed {
            out.push(pass1[pos]);
            pos += 1;
        }
    }

    out.into_iter().collect()
}

// --- 7. Postprocessor: Clean Ruby & Parens (Korean body only) ---

fn rb_rp_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?is)</?rb\b[^>]*>|<rp\b[^>]*>.*?</rp>").expect("valid rb_rp_re")
    })
}

fn ruby_tag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?is)<ruby\b[^>]*>(.*?)<rt\b[^>]*>(.*?)</rt>.*?</ruby>")
            .expect("valid ruby_tag_re")
    })
}

fn jp_or_kanji_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"[\u{3040}-\u{309F}\u{30A0}-\u{30FF}\u{4E00}-\u{9FFF}\u{FF65}-\u{FF9F}]")
            .expect("valid jp_or_kanji_re")
    })
}

fn hangul_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[\u{AC00}-\u{D7AF}\u{1100}-\u{11FF}\u{3130}-\u{318F}]").expect("valid hangul_re"))
}

fn cyrillic_paren_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r" *\(([\u{0400}-\u{04FF}\s]+)\)").expect("valid cyrillic_paren_re")
    })
}

fn cyrillic_kr_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"[\u{0400}-\u{04FF}]+\s*\(([\u{AC00}-\u{D7AF}[^)]]+)\)")
            .expect("valid cyrillic_kr_re")
    })
}

fn kr_jp_paren_gloss_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"([\u{AC00}-\u{D7AF}])\s*\(([^()]*[\u{3040}-\u{30FF}\u{4E00}-\u{9FFF}][^()]*)\)")
            .expect("valid kr_jp_paren_gloss_re")
    })
}

fn strip_duplicate_parens(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '(' {
            if let Some(close_rel) = chars[i + 1..].iter().position(|&c| c == ')') {
                let inner: String = chars[i + 1..i + 1 + close_rel].iter().collect();
                let inner_trimmed = inner.trim();
                if !inner_trimmed.is_empty() && out.ends_with(inner_trimmed) {
                    i = i + 1 + close_rel + 1;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

pub fn clean_ruby_and_parens(input: &str) -> String {
    let mut s = rb_rp_re().replace_all(input, "").into_owned();

    // Clean <ruby>base<rt>ruby</rt></ruby> into clean Korean body text
    s = ruby_tag_re()
        .replace_all(&s, |caps: &regex::Captures| {
            let base = caps.get(1).map(|m| m.as_str()).unwrap_or("").trim();
            let ruby = caps.get(2).map(|m| m.as_str()).unwrap_or("").trim();
            if base.is_empty() {
                return ruby.to_string();
            }
            if jp_or_kanji_re().is_match(base)
                && !ruby.is_empty()
                && (!jp_or_kanji_re().is_match(ruby) || hangul_re().is_match(ruby))
                && base != ruby
            {
                // Swap: Korean ruby becomes main body text
                ruby.to_string()
            } else if hangul_re().is_match(base) {
                base.to_string()
            } else if hangul_re().is_match(ruby) {
                ruby.to_string()
            } else {
                base.to_string()
            }
        })
        .into_owned();

    // Remove Cyrillic hallucinations and normalize (・) before JP paren gloss cleanup
    s = cyrillic_kr_re().replace_all(&s, "$1").into_owned();
    s = cyrillic_paren_re().replace_all(&s, "").into_owned();
    s = s.replace("(・)", "・");
    s = kr_jp_paren_gloss_re()
        .replace_all(&s, |caps: &regex::Captures| {
            let inner = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            if jp_or_kanji_re().is_match(inner) && !hangul_re().is_match(inner) {
                caps.get(1).map(|m| m.as_str()).unwrap_or("").to_string()
            } else {
                caps.get(0).map(|m| m.as_str()).unwrap_or("").to_string()
            }
        })
        .into_owned();
    s = strip_duplicate_parens(&s);
    s.trim().to_string()
}

// --- 8. Lightweight Untranslated Check ---

fn html_strip_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<[^>]*>").expect("valid html_strip_re"))
}

fn kana_only_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"[\u{3040}-\u{309F}\u{30A0}-\u{30FF}\u{FF65}-\u{FF9F}]")
            .expect("valid kana_only_re")
    })
}

pub fn is_obviously_untranslated(orig_raw: &str, trans: &str) -> bool {
    let trans_plain = html_strip_re().replace_all(trans, "");
    let trans_trimmed = trans_plain.trim();
    if trans_trimmed.is_empty() {
        return true;
    }
    if kana_only_re().is_match(trans_trimmed) {
        return true;
    }
    let orig_plain = html_strip_re().replace_all(orig_raw, "");
    let orig_trimmed = orig_plain.trim();
    if jp_or_kanji_re().is_match(orig_trimmed) && trans_trimmed == orig_trimmed {
        return true;
    }
    let orig_non_ws = orig_trimmed.chars().filter(|c| !c.is_whitespace()).count();
    let trans_non_ws = trans_trimmed.chars().filter(|c| !c.is_whitespace()).count();
    orig_non_ws >= 20 && trans_non_ws <= 4
}

// --- 9. Two-Tier Model-Key Blacklist (Session + 1-Hour Persistent) ---

#[derive(Debug, Default, Serialize, Deserialize)]
struct HourlyBlacklistFile {
    entries: HashMap<String, u64>,
}

#[derive(Debug, Clone)]
pub struct ModelKeyBlacklist {
    session_failed: HashSet<(String, String)>,
    session_rate_limited: HashSet<(String, String)>,
    hourly_failed: HashMap<String, u64>,
    persist_path: Option<PathBuf>,
}

impl ModelKeyBlacklist {
    pub fn load_default() -> Self {
        let path = resolve_portable_root().join("sessions").join("blacklist.json");
        Self::load_from_path(Some(path))
    }

    #[cfg(test)]
    pub fn in_memory() -> Self {
        Self::load_from_path(None)
    }

    pub fn load_from_path(path: Option<PathBuf>) -> Self {
        let now_hour = current_hour_bucket();
        let mut hourly_failed = HashMap::new();
        if let Some(p) = &path {
            if let Ok(content) = fs::read_to_string(p) {
                if let Ok(parsed) = serde_json::from_str::<HourlyBlacklistFile>(&content) {
                    for (k, h) in parsed.entries {
                        if h == now_hour {
                            hourly_failed.insert(k, h);
                        }
                    }
                }
            }
        }
        Self {
            session_failed: HashSet::new(),
            session_rate_limited: HashSet::new(),
            hourly_failed,
            persist_path: path,
        }
    }

    fn key_model_pair(api_key: &str, model_id: &str) -> (String, String) {
        (api_key.to_string(), model_id.to_string())
    }

    fn hashed_hourly_key(api_key: &str, model_id: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(api_key.as_bytes());
        hasher.update(b"::");
        hasher.update(model_id.as_bytes());
        let hex_str = hex::encode(hasher.finalize());
        hex_str[..16].to_string()
    }

    pub fn is_blocked(&mut self, api_key: &str, model_id: &str) -> bool {
        let pair = Self::key_model_pair(api_key, model_id);
        if self.session_failed.contains(&pair) || self.session_rate_limited.contains(&pair) {
            return true;
        }
        let hkey = Self::hashed_hourly_key(api_key, model_id);
        let now_hour = current_hour_bucket();
        if let Some(&bucket) = self.hourly_failed.get(&hkey) {
            if bucket == now_hour {
                return true;
            }
            self.hourly_failed.remove(&hkey);
        }
        false
    }

    pub fn is_rate_limited(&self, api_key: &str, model_id: &str) -> bool {
        self.session_rate_limited
            .contains(&Self::key_model_pair(api_key, model_id))
    }

    pub fn is_hourly_blocked(&mut self, api_key: &str, model_id: &str) -> bool {
        let hkey = Self::hashed_hourly_key(api_key, model_id);
        let now_hour = current_hour_bucket();
        if let Some(&bucket) = self.hourly_failed.get(&hkey) {
            if bucket == now_hour {
                return true;
            }
            self.hourly_failed.remove(&hkey);
        }
        false
    }

    pub fn mark_session_failed(&mut self, api_key: &str, model_id: &str) {
        self.session_failed
            .insert(Self::key_model_pair(api_key, model_id));
    }

    pub fn mark_session_rate_limited(&mut self, api_key: &str, model_id: &str) {
        self.session_rate_limited
            .insert(Self::key_model_pair(api_key, model_id));
    }

    pub fn mark_hourly_failed(&mut self, api_key: &str, model_id: &str) {
        let now_hour = current_hour_bucket();
        let hkey = Self::hashed_hourly_key(api_key, model_id);
        self.hourly_failed.insert(hkey, now_hour);
        self.hourly_failed.retain(|_, &mut b| b == now_hour);
        self.save_hourly();
    }

    pub fn clear_session_failures(&mut self) {
        self.session_failed.clear();
    }

    fn save_hourly(&self) {
        let Some(p) = &self.persist_path else {
            return;
        };
        if let Some(parent) = p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let payload = HourlyBlacklistFile {
            entries: self.hourly_failed.clone(),
        };
        if let Ok(json) = serde_json::to_string_pretty(&payload) {
            let _ = fs::write(p, json);
        }
    }
}

fn current_hour_bucket() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() / 3600)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_base52_id_round_trip() {
        let samples = [0, 1, 25, 26, 51, 52, 53, 100, 2755, 2756, 2757, 10_000, 143_363];
        for n in samples {
            let enc = encode_id(n);
            assert!((1..=6).contains(&enc.len()), "id len out of range for {n}: {enc}");
            assert_eq!(decode_id(&enc), Some(n), "round-trip failed for {n} ({enc})");
        }
        assert_eq!(encode_id(0), "A");
        assert_eq!(encode_id(25), "Z");
        assert_eq!(encode_id(26), "a");
        assert_eq!(encode_id(51), "z");
        assert_eq!(encode_id(52), "AA");
        assert_eq!(encode_id(2755), "zz");
        assert_eq!(encode_id(2756), "AAA");
        assert_eq!(decode_id(""), None);
        assert_eq!(decode_id("A1"), None);
        assert_eq!(decode_id("AAAAAAA"), None);
    }

    #[test]
    fn test_skip_array_path_compression_and_chunking() {
        let lines = vec![
            "一行目です。".to_string(),
            String::new(),
            "二行目です。".to_string(),
            "三行目です。".to_string(),
        ];
        let mut skip = SkipArray::new(lines.len());
        skip.mark_done(1); // blank line

        let c1 = skip.build_chunk(&lines, 100);
        assert_eq!(c1.len(), 3);
        assert_eq!(c1[0].0, 0);
        assert_eq!(c1[1].0, 2);
        assert_eq!(c1[2].0, 3);

        // Partial completion (line 0 and 2 done)
        skip.mark_done(0);
        skip.mark_done(2);
        let c2 = skip.build_chunk(&lines, 100);
        assert_eq!(c2, vec![(3, "三行目です。".to_string())]);

        skip.mark_done(3);
        assert!(skip.is_all_done());
    }

    #[test]
    fn test_compress_repetition() {
        let kana = "あっあっあっあっあっあっあっあっあっあっ";
        let comp = compress_repetition("ああああああああああ");
        assert_eq!(comp, "ああああああ");
        let small_mix = "はぁぁぁぁぁぁぁぁぁ";
        assert_eq!(compress_repetition(small_mix), "はああああああ");
        let phrase = "테스트".repeat(12);
        assert_eq!(compress_repetition(&phrase), "테스트".repeat(6));
        assert!(!compress_repetition(kana).is_empty());
    }

    #[test]
    fn test_stream_parser_maps_ids_and_skips_context() {
        let mut parser = XmlLineStreamParser::new(1);
        let events1 = parser.feed_chunk("<main id=\"번역\">\n<p id=\"A\">이전 문맥</p>\n<p id=\"B\">첫 <em>번역</em></p>\n");
        assert_eq!(
            events1,
            vec![StreamLineEvent::Translated {
                rel_idx: Some(0),
                text: "첫 <em>번역</em>".to_string()
            }]
        );
        let events2 = parser.feed_chunk("<p>두 번째 번역</p>\n<hr id=\"ChapterSeparator\">\n");
        assert_eq!(
            events2,
            vec![
                StreamLineEvent::Translated {
                    rel_idx: None,
                    text: "두 번째 번역".to_string()
                },
                StreamLineEvent::ChapterSeparator
            ]
        );
    }

    #[test]
    fn test_clean_ruby_and_parens_and_untranslated_check() {
        assert_eq!(
            clean_ruby_and_parens("<ruby>漢字<rp>(</rp><rt>한자</rt><rp>)</rp></ruby> 테스트(테스트)"),
            "한자 테스트"
        );
        assert_eq!(
            clean_ruby_and_parens("Текст(텍스트) (Текст) 항목(・)A"),
            "텍스트 항목・A"
        );
        assert!(!is_obviously_untranslated("剣を抜く", "검을 뽑다"));
        assert!(!is_obviously_untranslated("魔法少女", "마법少女")); // partial kanji won't loop 5x
        assert!(is_obviously_untranslated("魔法少女", "魔法少女")); // exact echo -> retry
        assert!(is_obviously_untranslated("あいう", "あいう")); // kana remaining -> retry
        // Severed translation fragment guard
        assert!(is_obviously_untranslated(
            "唐突に声を荒らげたココちゃんに、ボクらはびくりと肩を震わせた。",
            "갑작"
        ));
        assert!(is_obviously_untranslated(
            "「たしかにマーゴちゃんは声真似ができるかもしれないけど……でも、なにも声真似じゃなくたってミリアちゃんの声を偽装することは可能なはずだよ」",
            "지요."
        ));
        assert!(!is_obviously_untranslated("……なるほど。", "……과연."));
    }

    #[test]
    fn test_stream_parser_discards_unclosed_eof_and_joins_multiline_p() {
        let mut parser = XmlLineStreamParser::new(1);
        let ev1 = parser.feed_chunk(
            "<main id=\"번역\">\n<p id=\"1\">이전</p>\n<p id=\"2\">첫 줄\n둘째 줄</p>\n<p id=\"3\">갑작",
        );
        assert_eq!(
            ev1,
            vec![StreamLineEvent::Translated {
                rel_idx: Some(0),
                text: "첫 줄 둘째 줄".to_string()
            }]
        );
        // Unclosed trailing EOF fragment must NOT be emitted
        assert!(parser.finish().is_empty());

        let mut parser2 = XmlLineStreamParser::new(0);
        assert!(parser2
            .feed_chunk("<p id=\"1\">완전한 문장</p>\n<p id=\"2\">잘린")
            .len()
            == 1);
        assert!(parser2.finish().is_empty());
    }

    #[test]
    fn test_blacklist_two_tier_behavior() {
        let mut bl = ModelKeyBlacklist::in_memory();
        assert!(!bl.is_blocked("k1", "m1"));
        bl.mark_session_failed("k1", "m1");
        assert!(bl.is_blocked("k1", "m1"));
        assert!(!bl.is_hourly_blocked("k1", "m1"));
        bl.clear_session_failures();
        assert!(!bl.is_blocked("k1", "m1"));

        // Rate-limited model/key must remain excluded for the rest of the session
        bl.mark_session_rate_limited("k1", "m_rl");
        assert!(bl.is_blocked("k1", "m_rl"));
        assert!(bl.is_rate_limited("k1", "m_rl"));
        bl.clear_session_failures();
        assert!(bl.is_blocked("k1", "m_rl"));

        bl.mark_hourly_failed("k1", "m1");
        assert!(bl.is_blocked("k1", "m1"));
        assert!(bl.is_hourly_blocked("k1", "m1"));
        bl.clear_session_failures();
        assert!(bl.is_blocked("k1", "m1"));
    }

    #[test]
    fn test_build_translation_prompt_multi_prev_and_lookahead() {
        let prev: Vec<(String, String)> = (1..=5)
            .map(|i| (format!("原{i}"), format!("번{i}")))
            .collect();
        let batch = vec!["本1".to_string(), "本2".to_string()];
        let lookahead = vec!["後1".to_string(), "後2".to_string()];

        let default_style = TranslationStyleConfig::default();

        // Non-prefill: previous context in unnumbered reference section, batch starts at id="1"
        let (msgs, ctx_cnt) =
            build_translation_prompt("", &default_style, &prev, &batch, &lookahead, false);
        assert_eq!(ctx_cnt, 0);
        assert!(msgs[0].content.contains("이전문맥"));
        assert!(msgs[0].content.contains("후속원문"));
        assert!(msgs[0].content.contains("furigana"));
        assert!(msgs[0].content.contains("[Style]"));
        assert!(msgs[0].content.contains("해라체"));
        assert!(msgs[1].content.contains("<main id=\"이전문맥\">"));
        assert!(msgs[1].content.contains("<p>原1 => 번1</p>"));
        assert!(!msgs[1].content.contains("<main id=\"번역\">"));
        assert!(msgs[1].content.contains("<p id=\"1\">本1</p>"));
        assert!(msgs[1].content.contains("<p id=\"2\">本2</p>"));
        assert!(msgs[1].content.contains("<main id=\"후속원문\">"));
        assert!(msgs[1].content.contains("<p>後1</p>"));

        // Prefill: keeps assistant prefill and offset IDs
        let (p_msgs, p_ctx) =
            build_translation_prompt("", &default_style, &prev, &batch, &lookahead, true);
        assert_eq!(p_ctx, 5);
        assert_eq!(p_msgs.len(), 3);
        assert!(p_msgs[1].content.contains("<p id=\"6\">本1</p>"));
        assert!(p_msgs[1].content.contains("<p id=\"7\">本2</p>"));
        assert_eq!(p_msgs[2].role, "assistant");
        assert!(p_msgs[2].content.starts_with("<main id=\"번역\">"));
    }

    #[test]
    fn test_build_style_instructions_presets_tones_and_quotes() {
        let s1 = TranslationStyleConfig::default();
        let t1 = build_style_instructions(&s1);
        assert!(t1.contains("해라체"));
        assert!(t1.contains("표준 소설체"));
        assert!(t1.contains("Convert 「...」"));

        let s2 = TranslationStyleConfig {
            preset: StylePreset::LightNovel,
            narration_tone: NarrationTone::Polite,
            convert_quotes: false,
            custom_style_note: String::new(),
        };
        let t2 = build_style_instructions(&s2);
        assert!(t2.contains("해요체"));
        assert!(t2.contains("웹소설체"));
        assert!(t2.contains("Preserve original 「...」"));

        let s3 = TranslationStyleConfig {
            preset: StylePreset::Literary,
            narration_tone: NarrationTone::Formal,
            convert_quotes: true,
            custom_style_note: String::new(),
        };
        let t3 = build_style_instructions(&s3);
        assert!(t3.contains("하십시오체"));
        assert!(t3.contains("문학체"));

        let s4 = TranslationStyleConfig {
            preset: StylePreset::Literal,
            narration_tone: NarrationTone::Plain,
            convert_quotes: true,
            custom_style_note: String::new(),
        };
        let t4 = build_style_instructions(&s4);
        assert!(t4.contains("직역체"));

        let s5 = TranslationStyleConfig {
            preset: StylePreset::Custom,
            narration_tone: NarrationTone::Formal,
            convert_quotes: false,
            custom_style_note: "1인칭 독백체 유지".to_string(),
        };
        let t5 = build_style_instructions(&s5);
        assert!(!t5.contains("하십시오체"));
        assert!(!t5.contains("Prose style"));
        assert!(t5.contains("Preserve original 「...」"));
        assert!(t5.contains("1인칭 독백체 유지"));
    }

    #[test]
    fn test_apply_quote_style() {
        assert_eq!(
            apply_quote_style("「안녕」 『그렇구나』", true),
            "\"안녕\" '그렇구나'"
        );
        assert_eq!(
            apply_quote_style("「안녕」 『그렇구나』", false),
            "「안녕」 『그렇구나』"
        );
    }

    #[test]
    fn test_stream_parser_ignores_prev_context_section() {
        let mut parser = XmlLineStreamParser::new(0);
        let evs = parser.feed_chunk(
            "<main id=\"이전문맥\">\n<p>原1 => 번1</p>\n</main>\n<main id=\"번역\">\n<p id=\"1\">본문 첫 줄</p>\n</main>\n",
        );
        assert_eq!(
            evs,
            vec![StreamLineEvent::Translated {
                rel_idx: Some(0),
                text: "본문 첫 줄".to_string()
            }]
        );
    }

    #[test]
    fn test_clean_ruby_and_parens_strips_jp_gloss_only() {
        assert_eq!(clean_ruby_and_parens("마법소녀(魔法少女)는"), "마법소녀는");
        assert_eq!(clean_ruby_and_parens("한나(ハンナ) 쨩"), "한나 쨩");
        assert_eq!(clean_ruby_and_parens("테스트(참고 설명)"), "테스트(참고 설명)");
        assert_eq!(
            clean_ruby_and_parens("소녀(원문 少女)"),
            "소녀(원문 少女)"
        );
    }

    #[test]
    fn test_stream_parser_ignores_lookahead_section() {
        let mut parser = XmlLineStreamParser::new(5);
        let evs = parser.feed_chunk(
            "<main id=\"후속원문\">\n<p>참고1</p>\n</main>\n<main id=\"번역\">\n<p id=\"5\">이전</p>\n<p id=\"6\">첫번역</p>\n</main>\n",
        );
        assert_eq!(
            evs,
            vec![StreamLineEvent::Translated {
                rel_idx: Some(0),
                text: "첫번역".to_string()
            }]
        );
    }

    #[test]
    fn test_stream_parser_handles_inline_closing_main_tag() {
        let mut p1 = XmlLineStreamParser::new(0);
        let evs1 = p1.feed_chunk("<main id=\"번역\"><p id=\"1\">단일줄</p></main>\n");
        assert_eq!(
            evs1,
            vec![StreamLineEvent::Translated {
                rel_idx: Some(0),
                text: "단일줄".to_string()
            }]
        );

        let mut p2 = XmlLineStreamParser::new(0);
        let evs2 = p2.feed_chunk("<p id=\"1\">첫줄</p>\n<p id=\"2\">둘째줄</p></main>\n");
        assert_eq!(
            evs2,
            vec![
                StreamLineEvent::Translated {
                    rel_idx: Some(0),
                    text: "첫줄".to_string()
                },
                StreamLineEvent::Translated {
                    rel_idx: Some(1),
                    text: "둘째줄".to_string()
                }
            ]
        );

        let mut p3 = XmlLineStreamParser::new(0);
        assert!(p3
            .feed_chunk("<main id=\"후속원문\"><p>참고</p></main>\n")
            .is_empty());
    }

    #[test]
    fn test_stream_parser_accepts_korean_inside_mirrored_orig_main_and_skips_japanese_echo() {
        let mut p1 = XmlLineStreamParser::new(0);
        let evs1 = p1.feed_chunk(
            "<main id=\"원문\">\n<p id=\"1\">Prologue</p>\n<p id=\"2\">본 전자책을 보여주는...</p>\n<p id=\"3\">세로쓰기로...</p>\n</main>\n",
        );
        assert_eq!(
            evs1,
            vec![
                StreamLineEvent::Translated {
                    rel_idx: Some(0),
                    text: "Prologue".to_string()
                },
                StreamLineEvent::Translated {
                    rel_idx: Some(1),
                    text: "본 전자책을 보여주는...".to_string()
                },
                StreamLineEvent::Translated {
                    rel_idx: Some(2),
                    text: "세로쓰기로...".to_string()
                },
            ]
        );

        let mut p2 = XmlLineStreamParser::new(0);
        let evs2 = p2.feed_chunk(
            "<main id=\"원문\">\n<p id=\"1\">魔法少女ノ魔女裁判</p>\n</main>\n<main id=\"번역\">\n<p id=\"1\">마법소녀의 마녀재판</p>\n</main>\n",
        );
        assert_eq!(
            evs2,
            vec![StreamLineEvent::Translated {
                rel_idx: Some(0),
                text: "마법소녀의 마녀재판".to_string()
            }]
        );

        let mut p3 = XmlLineStreamParser::new(0);
        let evs3 = p3.feed_chunk("<main id=\"원문\"><p id=\"1\">한국어 한 줄</p></main>\n");
        assert_eq!(
            evs3,
            vec![StreamLineEvent::Translated {
                rel_idx: Some(0),
                text: "한국어 한 줄".to_string()
            }]
        );

        let mut p4 = XmlLineStreamParser::new(0);
        assert!(p4
            .feed_chunk("<main id=\"후속원문\">\n<p>한국어라도 무시</p>\n</main>\n")
            .is_empty());
    }

    #[test]
    fn test_stream_parser_handles_multiple_p_tags_on_one_line() {
        let mut p = XmlLineStreamParser::new(0);
        let evs = p.feed_chunk("<p id=\"1\">첫째</p><p id=\"2\">둘째</p>\n");
        assert_eq!(
            evs,
            vec![
                StreamLineEvent::Translated {
                    rel_idx: Some(0),
                    text: "첫째".to_string()
                },
                StreamLineEvent::Translated {
                    rel_idx: Some(1),
                    text: "둘째".to_string()
                }
            ]
        );
    }
}
