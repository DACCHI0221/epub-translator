use crate::epub::bilingual::{CLASS_IMG_CAPTION, CLASS_ORIG, CLASS_TRANS};
use crate::epub::reader::{posix_dirname, posix_join, RawEpubArchive};
use crate::models::{
    BilingualMode, Chapter, ChapterElement, EpubDocument, ParagraphBlock, Sentence, SentenceStatus,
};
use kuchikiki::traits::TendrilSink;
use kuchikiki::{NodeData, NodeRef};
use regex::Regex;
use std::collections::HashSet;
use std::path::Path;
use std::sync::OnceLock;

fn self_closing_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"<(area|base|br|col|embed|hr|img|input|link|meta|param|source|track|wbr|image)\b([^>]*?)\s*/>|<([a-zA-Z][a-zA-Z0-9:-]*)\b([^>]*?)\s*/>",
        )
        .expect("valid self-closing regex")
    })
}

fn xml_decl_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*<\?xml[^>]*\?>\s*").expect("valid xml decl regex"))
}

pub fn expand_non_void_self_closing(html: &str) -> String {
    let without_decl = xml_decl_re().replace(html, "");
    self_closing_re()
        .replace_all(&without_decl, |caps: &regex::Captures| {
            if let Some(void_tag) = caps.get(1) {
                let attrs = caps.get(2).map(|m| m.as_str()).unwrap_or("");
                format!("<{}{}/>", void_tag.as_str(), attrs)
            } else if let Some(tag) = caps.get(3) {
                let attrs = caps.get(4).map(|m| m.as_str()).unwrap_or("");
                format!("<{0}{1}></{0}>", tag.as_str(), attrs)
            } else {
                caps[0].to_string()
            }
        })
        .into_owned()
}

pub fn parse_html_document(raw_bytes: &[u8]) -> NodeRef {
    let html_str = String::from_utf8_lossy(raw_bytes);
    let prepared = expand_non_void_self_closing(&html_str);
    kuchikiki::parse_html().one(prepared)
}

pub fn parse_html_fragment(inner_html: &str) -> Vec<NodeRef> {
    let wrapped = format!(
        "<!DOCTYPE html><html><body>{}</body></html>",
        expand_non_void_self_closing(inner_html)
    );
    let doc = kuchikiki::parse_html().one(wrapped);
    let mut nodes = Vec::new();
    if let Ok(body) = doc.select_first("body") {
        let children: Vec<NodeRef> = body.as_node().children().collect();
        for child in children {
            child.detach();
            nodes.push(child);
        }
    }
    nodes
}

pub fn parse_epub_document(
    source_path: &Path,
    raw: RawEpubArchive,
    is_edit_mode: bool,
) -> Result<EpubDocument, String> {
    let html_set: HashSet<&str> = raw.spine_html_paths.iter().map(|s| s.as_str()).collect();
    let mut other_entries = Vec::new();
    for name in &raw.entry_order {
        if !html_set.contains(name.as_str()) {
            if let Some(bytes) = raw.entries.get(name) {
                other_entries.push((name.clone(), bytes.clone()));
            }
        }
    }

    let mut chapters = Vec::with_capacity(raw.spine_html_paths.len());
    let mut detected_bilingual: Option<BilingualMode> = None;

    for filename in &raw.spine_html_paths {
        let raw_bytes = raw
            .entries
            .get(filename)
            .cloned()
            .unwrap_or_default();
        let (chapter, ch_bilingual) =
            parse_chapter(&raw_bytes, filename, &raw, is_edit_mode);
        if detected_bilingual.is_none() {
            detected_bilingual = ch_bilingual;
        }
        chapters.push(chapter);
    }

    Ok(EpubDocument {
        source_path: source_path.to_path_buf(),
        opf_path: raw.opf_path,
        chapters,
        other_entries,
        detected_bilingual,
    })
}

pub fn unwrap_kobospans(root: &NodeRef) {
    let spans: Vec<NodeRef> = root
        .descendants()
        .filter(|n| {
            if let Some(el) = n.as_element() {
                if el.name.local.as_ref().eq_ignore_ascii_case("span") {
                    let attrs = el.attributes.borrow();
                    if attrs.map.is_empty() {
                        return true;
                    }
                    if let Some(cls) = attrs.get("class") {
                        return cls.split_whitespace().any(|c| c == "kobospan");
                    }
                }
            }
            false
        })
        .collect();

    // Unwrap in reverse order so nested spans unwrap cleanly bottom-up
    for span in spans.into_iter().rev() {
        let children: Vec<NodeRef> = span.children().collect();
        for child in children {
            span.insert_before(child);
        }
        span.detach();
    }
}

pub fn has_class(node: &NodeRef, class_name: &str) -> bool {
    if let Some(el) = node.as_element() {
        if let Some(cls) = el.attributes.borrow().get("class") {
            return cls.split_whitespace().any(|c| c == class_name);
        }
    }
    false
}

pub fn get_classes_without(node: &NodeRef, exclude: &[&str]) -> Vec<String> {
    if let Some(el) = node.as_element() {
        if let Some(cls) = el.attributes.borrow().get("class") {
            return cls
                .split_whitespace()
                .filter(|c| !exclude.contains(c))
                .map(|c| c.to_string())
                .collect();
        }
    }
    Vec::new()
}

pub fn is_block_tag_name(name: &str) -> bool {
    matches!(
        name,
        "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li" | "div"
    )
}

pub fn is_valid_block_tag(node: &NodeRef) -> bool {
    let Some(el) = node.as_element() else {
        return false;
    };
    let name = el.name.local.as_ref();
    if !is_block_tag_name(name) {
        return false;
    }
    if node.text_contents().trim().is_empty() {
        return false;
    }
    for desc in node.descendants() {
        if desc == *node {
            continue;
        }
        if let Some(d_el) = desc.as_element() {
            let d_name = d_el.name.local.as_ref();
            if matches!(d_name, "img" | "image" | "svg" | "figure") {
                return false;
            }
            if matches!(d_name, "p" | "div" | "ul" | "li" | "h1" | "h2") {
                return false;
            }
        }
    }
    true
}

#[derive(Debug, Clone)]
pub enum ChapterTarget {
    Single(NodeRef),
    BilingualPair {
        first: NodeRef,
        second: NodeRef,
        first_is_trans: bool,
    },
}

pub fn collect_chapter_targets(
    doc: &NodeRef,
    bilingual_edit_mode: bool,
) -> (Vec<ChapterTarget>, Option<BilingualMode>) {
    let mut targets = Vec::new();
    let mut visited_nodes: Vec<NodeRef> = Vec::new();
    let mut detected: Option<BilingualMode> = None;

    let candidates: Vec<NodeRef> = doc
        .descendants()
        .filter(|n| {
            n.as_element()
                .map(|el| is_block_tag_name(el.name.local.as_ref()))
                .unwrap_or(false)
        })
        .collect();

    for node in candidates {
        if visited_nodes.iter().any(|v| v == &node) {
            continue;
        }
        if has_class(&node, CLASS_IMG_CAPTION) {
            mark_subtree_visited(&node, &mut visited_nodes);
            continue;
        }

        if bilingual_edit_mode {
            let is_trans = has_class(&node, CLASS_TRANS);
            let is_orig = has_class(&node, CLASS_ORIG);
            if is_trans || is_orig {
                if let Some(next_el) = next_element_sibling(&node) {
                    let partner_matches = (is_trans && has_class(&next_el, CLASS_ORIG))
                        || (is_orig && has_class(&next_el, CLASS_TRANS));
                    if partner_matches {
                        if detected.is_none() {
                            detected = Some(if is_trans {
                                BilingualMode::TransAboveOrig
                            } else {
                                BilingualMode::OrigAboveTrans
                            });
                        }
                        mark_subtree_visited(&node, &mut visited_nodes);
                        mark_subtree_visited(&next_el, &mut visited_nodes);
                        targets.push(ChapterTarget::BilingualPair {
                            first: node,
                            second: next_el,
                            first_is_trans: is_trans,
                        });
                        continue;
                    }
                }
                // Unpaired bilingual tag
                mark_subtree_visited(&node, &mut visited_nodes);
                targets.push(ChapterTarget::Single(node));
                continue;
            }
        }

        if is_valid_block_tag(&node) {
            mark_subtree_visited(&node, &mut visited_nodes);
            targets.push(ChapterTarget::Single(node));
        }
    }

    (targets, detected)
}

fn next_element_sibling(node: &NodeRef) -> Option<NodeRef> {
    let mut cur = node.next_sibling();
    while let Some(sib) = cur {
        match sib.data() {
            NodeData::Element(_) => return Some(sib),
            NodeData::Text(t) => {
                if !t.borrow().trim().is_empty() {
                    return None;
                }
            }
            NodeData::Comment(_) => {}
            _ => return None,
        }
        cur = sib.next_sibling();
    }
    None
}

fn mark_subtree_visited(node: &NodeRef, visited: &mut Vec<NodeRef>) {
    for d in node.inclusive_descendants() {
        visited.push(d);
    }
}

fn parse_chapter(
    raw_bytes: &[u8],
    filename: &str,
    archive: &RawEpubArchive,
    is_edit_mode: bool,
) -> (Chapter, Option<BilingualMode>) {
    let doc = parse_html_document(raw_bytes);
    if !is_edit_mode {
        unwrap_kobospans(&doc);
    }

    let (targets, detected_bilingual) = collect_chapter_targets(&doc, is_edit_mode);

    let safe_fname: String = filename
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();

    // Map each target's primary node pointer to its constructed ParagraphBlock
    let mut blocks_by_node: Vec<(NodeRef, ParagraphBlock)> = Vec::with_capacity(targets.len());
    for (idx, target) in targets.iter().enumerate() {
        let tag_id = format!("{safe_fname}_tag_{idx}");
        match target {
            ChapterTarget::Single(node) => {
                let el = node.as_element().unwrap();
                let tag_name = el.name.local.to_string();
                let orig_classes = get_classes_without(node, &[CLASS_TRANS, CLASS_ORIG]);
                let attrs_borrowed = el.attributes.borrow();
                let orig_id_attr = attrs_borrowed.get("id").map(|s| s.to_string());
                let orig_attrs: Vec<(String, String)> = attrs_borrowed
                    .map
                    .iter()
                    .filter(|(k, _)| {
                        let name = k.local.as_ref();
                        name != "class" && name != "id" && name != "lang" && name != "xml:lang"
                    })
                    .map(|(k, v)| (k.local.to_string(), v.value.clone()))
                    .collect();
                drop(attrs_borrowed);

                let orig_html_with_ruby = serialize_children_xhtml(node).trim().to_string();
                let ai_html = serialize_children_ruby_flattened(node).trim().to_string();
                let plain_display = ruby_flattened_plain_text(node);

                let sentences_raw = split_into_sentences(&ai_html);
                let mut sentences = Vec::with_capacity(sentences_raw.len());
                for (j, sent) in sentences_raw.into_iter().enumerate() {
                    let (trans, html_prefix, html_suffix, status) = if is_edit_mode {
                        let (pfx, clean, sfx) = unwrap_outer_inline_wrappers(&sent);
                        (clean, pfx, sfx, SentenceStatus::Completed)
                    } else {
                        (String::new(), String::new(), String::new(), SentenceStatus::Pending)
                    };
                    let orig_display_sent = strip_html_tags(&sent);
                    sentences.push(Sentence {
                        sent_id: format!("{safe_fname}_sent_{idx}_{j}"),
                        tag_id: tag_id.clone(),
                        idx_in_tag: j,
                        orig_ai_html: sent,
                        orig_display: orig_display_sent,
                        trans,
                        html_prefix,
                        html_suffix,
                        status,
                        edited_by_user: false,
                    });
                }

                blocks_by_node.push((
                    node.clone(),
                    ParagraphBlock {
                        tag_id,
                        tag_name,
                        orig_classes,
                        orig_id_attr,
                        orig_attrs,
                        orig_html_with_ruby,
                        orig_display: plain_display,
                        sentences,
                        is_bilingual_pair: false,
                    },
                ));
            }
            ChapterTarget::BilingualPair {
                first,
                second,
                first_is_trans,
            } => {
                let (trans_node, orig_node) = if *first_is_trans {
                    (first, second)
                } else {
                    (second, first)
                };
                let el = trans_node.as_element().unwrap();
                let tag_name = el.name.local.to_string();
                let orig_classes = get_classes_without(trans_node, &[CLASS_TRANS, CLASS_ORIG]);

                let first_id = first
                    .as_element()
                    .and_then(|e| e.attributes.borrow().get("id").map(|s| s.to_string()));
                let second_id = second
                    .as_element()
                    .and_then(|e| e.attributes.borrow().get("id").map(|s| s.to_string()));
                let orig_id_attr = first_id.or(second_id);

                let orig_attrs: Vec<(String, String)> = el
                    .attributes
                    .borrow()
                    .map
                    .iter()
                    .filter(|(k, _)| {
                        let name = k.local.as_ref();
                        name != "class" && name != "id" && name != "lang" && name != "xml:lang"
                    })
                    .map(|(k, v)| (k.local.to_string(), v.value.clone()))
                    .collect();

                let orig_html_with_ruby = serialize_children_xhtml(orig_node).trim().to_string();
                let orig_display = ruby_flattened_plain_text(orig_node);
                let trans_html = serialize_children_xhtml(trans_node).trim().to_string();

                let trans_sentences = split_into_sentences(&trans_html);
                let mut sentences = Vec::with_capacity(trans_sentences.len());
                for (j, sent) in trans_sentences.into_iter().enumerate() {
                    let (pfx, clean, sfx) = unwrap_outer_inline_wrappers(&sent);
                    sentences.push(Sentence {
                        sent_id: format!("{safe_fname}_sent_{idx}_{j}"),
                        tag_id: tag_id.clone(),
                        idx_in_tag: j,
                        orig_ai_html: if j == 0 {
                            orig_display.clone()
                        } else {
                            String::new()
                        },
                        orig_display: if j == 0 {
                            orig_display.clone()
                        } else {
                            "...".to_string()
                        },
                        trans: clean,
                        html_prefix: pfx,
                        html_suffix: sfx,
                        status: SentenceStatus::Completed,
                        edited_by_user: false,
                    });
                }

                blocks_by_node.push((
                    first.clone(),
                    ParagraphBlock {
                        tag_id,
                        tag_name,
                        orig_classes,
                        orig_id_attr,
                        orig_attrs,
                        orig_html_with_ruby,
                        orig_display,
                        sentences,
                        is_bilingual_pair: true,
                    },
                ));
            }
        }
    }

    // Walk document in order to preserve interleaved text blocks & images for Direct Edit UI
    let mut elements = Vec::new();
    let mut emitted_nodes: Vec<NodeRef> = Vec::new();
    let base_dir = posix_dirname(filename);

    for node in doc.descendants() {
        if emitted_nodes.iter().any(|n| n == &node) {
            continue;
        }
        if let Some((_, block)) = blocks_by_node.iter().find(|(n, _)| n == &node) {
            elements.push(ChapterElement::Text(block.clone()));
            mark_subtree_visited(&node, &mut emitted_nodes);
            continue;
        }
        if has_class(&node, CLASS_IMG_CAPTION) {
            let lines: Vec<String> = node
                .children()
                .filter_map(|c| {
                    let t = c.text_contents();
                    let tr = t.trim();
                    (!tr.is_empty()).then(|| tr.to_string())
                })
                .collect();
            let caption_text = if lines.is_empty() {
                node.text_contents().trim().to_string()
            } else {
                lines.join("\n")
            };
            if !caption_text.is_empty() {
                if let Some(ChapterElement::Image { ocr_translation, .. }) = elements.last_mut() {
                    *ocr_translation = Some(caption_text);
                }
            }
            mark_subtree_visited(&node, &mut emitted_nodes);
            continue;
        }
        if let Some(el) = node.as_element() {
            let tag_name = el.name.local.as_ref();
            if tag_name == "img" || tag_name == "image" {
                let attrs = el.attributes.borrow();
                let src = attrs
                    .get("src")
                    .or_else(|| attrs.get("xlink:href"))
                    .or_else(|| {
                        attrs
                            .map
                            .iter()
                            .find(|(k, _)| k.local.as_ref() == "href")
                            .map(|(_, v)| v.value.as_str())
                    });
                if let Some(raw_src) = src {
                    let decoded = urlencoding::decode(raw_src)
                        .map(|c| c.into_owned())
                        .unwrap_or_else(|_| raw_src.to_string());
                    let target_path = posix_join(base_dir, &decoded);
                    let bytes = archive
                        .entries
                        .get(&target_path)
                        .cloned()
                        .unwrap_or_default();
                    if !bytes.is_empty() {
                        elements.push(ChapterElement::Image {
                            src_path: target_path,
                            bytes,
                            ocr_translation: None,
                        });
                    }
                }
            }
        }
    }

    (
        Chapter {
            filename: filename.to_string(),
            raw_bytes: raw_bytes.to_vec(),
            elements,
        },
        detected_bilingual,
    )
}

/// Exact port of Python `split_into_sentences` preserving quotes and inline HTML tags.
pub fn split_into_sentences(text: &str) -> Vec<String> {
    let mut sentences = Vec::new();
    let mut current = String::new();
    let mut quote_level: usize = 0;
    let mut in_html_tag = false;

    for ch in text.chars() {
        current.push(ch);
        if ch == '<' {
            in_html_tag = true;
        } else if ch == '>' {
            in_html_tag = false;
        } else if !in_html_tag {
            if matches!(ch, '「' | '『' | '(' | '〈') {
                quote_level += 1;
            } else if matches!(ch, '」' | '』' | ')' | '〉') {
                quote_level = quote_level.saturating_sub(1);
            } else if matches!(ch, '。' | '！' | '？' | '\n') && quote_level == 0 {
                let trimmed = current.trim();
                if !trimmed.is_empty() {
                    sentences.push(trimmed.to_string());
                }
                current.clear();
            }
        }
    }

    let trimmed = current.trim();
    if !trimmed.is_empty() {
        sentences.push(trimmed.to_string());
    }

    if sentences.is_empty() {
        vec![text.trim().to_string()]
    } else {
        sentences
    }
}

pub fn serialize_children_xhtml(node: &NodeRef) -> String {
    let mut out = String::new();
    for child in node.children() {
        serialize_node_xhtml(&child, &mut out);
    }
    out
}

pub fn serialize_node_xhtml(node: &NodeRef, out: &mut String) {
    match node.data() {
        NodeData::Document(_) | NodeData::DocumentFragment => {
            for child in node.children() {
                serialize_node_xhtml(&child, out);
            }
        }
        NodeData::Doctype(_) => {}
        NodeData::Text(t) => {
            out.push_str(&escape_xml_text(&t.borrow()));
        }
        NodeData::Comment(c) => {
            out.push_str("<!--");
            out.push_str(&c.borrow());
            out.push_str("-->");
        }
        NodeData::ProcessingInstruction(pi) => {
            let (target, data) = &*pi.borrow();
            out.push_str("<?");
            out.push_str(target);
            if !data.is_empty() {
                out.push(' ');
                out.push_str(data);
            }
            out.push_str("?>");
        }
        NodeData::Element(el) => {
            let tag = el.name.local.as_ref();
            out.push('<');
            out.push_str(tag);

            let attrs = el.attributes.borrow();
            for (k, v) in &attrs.map {
                out.push(' ');
                if let Some(prefix) = &v.prefix {
                    out.push_str(prefix.as_ref());
                    out.push(':');
                }
                out.push_str(k.local.as_ref());
                out.push_str("=\"");
                out.push_str(&escape_xml_attr(&v.value));
                out.push('"');
            }
            drop(attrs);

            if is_void_xhtml_tag(tag) {
                out.push_str("/>");
            } else {
                out.push('>');
                for child in node.children() {
                    serialize_node_xhtml(&child, out);
                }
                out.push_str("</");
                out.push_str(tag);
                out.push('>');
            }
        }
    }
}

pub fn serialize_children_ruby_flattened(node: &NodeRef) -> String {
    let mut out = String::new();
    for child in node.children() {
        serialize_node_ruby_flattened(&child, &mut out);
    }
    out
}

fn serialize_node_ruby_flattened(node: &NodeRef, out: &mut String) {
    match node.data() {
        NodeData::Text(t) => out.push_str(&escape_xml_text(&t.borrow())),
        NodeData::Element(el) => {
            let tag = el.name.local.as_ref();
            if tag.eq_ignore_ascii_case("ruby") {
                out.push_str(&flatten_ruby_node(node));
                return;
            }
            out.push('<');
            out.push_str(tag);
            let attrs = el.attributes.borrow();
            for (k, v) in &attrs.map {
                out.push(' ');
                if let Some(prefix) = &v.prefix {
                    out.push_str(prefix.as_ref());
                    out.push(':');
                }
                out.push_str(k.local.as_ref());
                out.push_str("=\"");
                out.push_str(&escape_xml_attr(&v.value));
                out.push('"');
            }
            drop(attrs);
            if is_void_xhtml_tag(tag) {
                out.push_str("/>");
            } else {
                out.push('>');
                for child in node.children() {
                    serialize_node_ruby_flattened(&child, out);
                }
                out.push_str("</");
                out.push_str(tag);
                out.push('>');
            }
        }
        _ => {}
    }
}

pub fn flatten_ruby_node(ruby_node: &NodeRef) -> String {
    let mut rb = String::new();
    let mut rt = String::new();
    collect_ruby_parts(ruby_node, false, &mut rb, &mut rt);
    let rb_trimmed = rb.trim();
    let rt_trimmed = rt.trim();
    if !rb_trimmed.is_empty() && !rt_trimmed.is_empty() {
        format!("{rb_trimmed}({rt_trimmed})")
    } else {
        format!("{rb_trimmed}{rt_trimmed}")
    }
}

fn collect_ruby_parts(node: &NodeRef, in_rt_or_rp: bool, rb: &mut String, rt: &mut String) {
    match node.data() {
        NodeData::Text(t) => {
            if !in_rt_or_rp {
                rb.push_str(&t.borrow());
            }
        }
        NodeData::Element(el) => {
            let tag = el.name.local.as_ref();
            if tag.eq_ignore_ascii_case("rt") {
                rt.push_str(node.text_contents().trim());
                return;
            }
            if tag.eq_ignore_ascii_case("rp") {
                return;
            }
            for child in node.children() {
                collect_ruby_parts(&child, in_rt_or_rp, rb, rt);
            }
        }
        _ => {
            for child in node.children() {
                collect_ruby_parts(&child, in_rt_or_rp, rb, rt);
            }
        }
    }
}

pub fn ruby_flattened_plain_text(node: &NodeRef) -> String {
    let mut out = String::new();
    collect_ruby_flattened_plain(node, &mut out);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn collect_ruby_flattened_plain(node: &NodeRef, out: &mut String) {
    match node.data() {
        NodeData::Text(t) => out.push_str(&t.borrow()),
        NodeData::Element(el) if el.name.local.as_ref().eq_ignore_ascii_case("ruby") => {
            out.push_str(&flatten_ruby_node(node));
        }
        NodeData::Element(_) => {
            for child in node.children() {
                collect_ruby_flattened_plain(&child, out);
            }
        }
        _ => {
            for child in node.children() {
                collect_ruby_flattened_plain(&child, out);
            }
        }
    }
}

pub fn strip_html_tags(html: &str) -> String {
    let nodes = parse_html_fragment(html);
    let mut text = String::new();
    for n in nodes {
        text.push_str(&n.text_contents());
    }
    text.trim().to_string()
}

/// Peels leading empty inline anchors (`<span id="..."/>`) and outer single-element
/// inline wrappers (`<a href="...">...</a>`, `<span class="...">...</span>`) so
/// edit mode displays clean text while preserving original HTML wrappers on save.
pub fn unwrap_outer_inline_wrappers(html: &str) -> (String, String, String) {
    let mut nodes = parse_html_fragment(html);
    let mut prefix = String::new();
    let mut suffix = String::new();

    loop {
        // Consume leading whitespace text or empty inline elements (e.g., <span id="page_7"></span>)
        while let Some(first) = nodes.first() {
            let is_empty_leading = match first.data() {
                NodeData::Text(t) => t.borrow().trim().is_empty(),
                NodeData::Element(el) => {
                    let tag = el.name.local.as_ref();
                    matches!(tag, "span" | "a")
                        && first.text_contents().trim().is_empty()
                        && !first
                            .descendants()
                            .any(|d| d.as_element().map(|de| de.name.local.as_ref() == "img").unwrap_or(false))
                }
                _ => false,
            };
            if is_empty_leading {
                let first_node = nodes.remove(0);
                serialize_node_xhtml(&first_node, &mut prefix);
            } else {
                break;
            }
        }

        // Consume trailing whitespace-only text nodes
        while let Some(last) = nodes.last() {
            let is_ws = matches!(last.data(), NodeData::Text(t) if t.borrow().trim().is_empty());
            if is_ws {
                let last_node = nodes.pop().unwrap();
                let mut tmp = String::new();
                serialize_node_xhtml(&last_node, &mut tmp);
                suffix = format!("{tmp}{suffix}");
            } else {
                break;
            }
        }

        // If single remaining node is an inline wrapper element, peel its open/close tag
        if nodes.len() == 1 {
            let single = nodes[0].clone();
            if let Some(el) = single.as_element() {
                let tag = el.name.local.as_ref();
                if matches!(tag, "a" | "span" | "em" | "strong" | "b" | "i" | "u" | "small") {
                    prefix.push('<');
                    prefix.push_str(tag);
                    let attrs = el.attributes.borrow();
                    for (k, v) in &attrs.map {
                        prefix.push(' ');
                        if let Some(p) = &v.prefix {
                            prefix.push_str(p.as_ref());
                            prefix.push(':');
                        }
                        prefix.push_str(k.local.as_ref());
                        prefix.push_str("=\"");
                        prefix.push_str(&escape_xml_attr(&v.value));
                        prefix.push('"');
                    }
                    drop(attrs);
                    prefix.push('>');
                    suffix = format!("</{tag}>{suffix}");
                    nodes = single.children().collect();
                    continue;
                }
            }
        }
        break;
    }

    let mut clean = String::new();
    for n in &nodes {
        serialize_node_xhtml(n, &mut clean);
    }
    let clean_trimmed = clean.trim().to_string();
    if clean_trimmed.is_empty() {
        (String::new(), html.to_string(), String::new())
    } else {
        (prefix, clean_trimmed, suffix)
    }
}

pub fn is_void_xhtml_tag(tag: &str) -> bool {
    matches!(
        tag,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

pub fn escape_xml_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn escape_xml_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}
