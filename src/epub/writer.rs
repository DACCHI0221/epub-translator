use crate::epub::bilingual::{
    apply_replace_rules, generate_bilingual_css, BILINGUAL_CSS_FILENAME, BILINGUAL_CSS_OPF_ID,
    CLASS_IMG_CAPTION, CLASS_ORIG, CLASS_TRANS,
};
use crate::epub::parser::{
    collect_chapter_targets, escape_xml_attr, escape_xml_text, has_class, is_void_xhtml_tag,
    parse_html_document, parse_html_fragment, unwrap_kobospans, ChapterTarget,
};
use crate::epub::reader::{posix_dirname, posix_join, posix_relative_path};
use crate::models::{
    BilingualConfig, BilingualMode, BilingualSaveMode, Chapter, ChapterElement, EpubDocument,
    ParagraphBlock,
};
use kuchikiki::{NodeData, NodeRef};
use regex::Regex;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::OnceLock;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn rtl_attr_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"page-progression-direction\s*=\s*["']rtl["']"#).expect("valid rtl regex")
    })
}

fn ja_lang_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(<dc:language[^>]*>)\s*(?:ja|jp|ja-JP)\s*(</dc:language>)"#)
            .expect("valid dc:language regex")
    })
}

fn vertical_rl_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"vertical-rl").expect("valid vertical-rl regex"))
}

fn jp_font_family_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b(?:serif-ja|sans-serif-jp)\s*,\s*").expect("valid jp font regex")
    })
}

pub fn write_epub_document(
    doc: &EpubDocument,
    output_path: &Path,
    save_mode: &BilingualSaveMode,
    resolved_bilingual_cfg: Option<&BilingualConfig>,
    replace_rules: &[(String, String)],
) -> Result<(), String> {
    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("출력 디렉터리 생성 실패: {e}"))?;
        }
    }

    let effective_bilingual: Option<BilingualConfig> = match save_mode {
        BilingualSaveMode::StripOriginal => None,
        BilingualSaveMode::ApplyConfig(cfg) => {
            if cfg.mode == BilingualMode::Off {
                None
            } else {
                Some(cfg.clone())
            }
        }
        BilingualSaveMode::KeepCurrent => doc.detected_bilingual.map(|mode| BilingualConfig {
            mode,
            ..BilingualConfig::default()
        }),
    };

    let opf_dir = doc
        .opf_path
        .as_deref()
        .map(posix_dirname)
        .unwrap_or("");
    let css_zip_path = posix_join(opf_dir, BILINGUAL_CSS_FILENAME);
    let write_bilingual_css = effective_bilingual.is_some();

    let tmp_path = output_path.with_extension("epub.tmp");
    let file = File::create(&tmp_path).map_err(|e| format!("출력 EPUB 생성 실패: {e}"))?;
    let mut zip = ZipWriter::new(file);

    // 1. Entry #0 MUST be uncompressed `mimetype` for Kobo / Kindle / EPUBCheck compliance
    let stored_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file("mimetype", stored_opts)
        .map_err(|e| format!("mimetype 엔트리 쓰기 실패: {e}"))?;
    zip.write_all(b"application/epub+zip")
        .map_err(|e| format!("mimetype 데이터 쓰기 실패: {e}"))?;

    let deflated_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut written_paths: HashSet<String> = HashSet::new();
    written_paths.insert("mimetype".to_string());

    // 2. Write chapters
    let was_bilingual_doc = doc.detected_bilingual.is_some();
    for chapter in &doc.chapters {
        let xhtml_bytes = render_chapter_xhtml(
            chapter,
            was_bilingual_doc,
            effective_bilingual.as_ref(),
            save_mode,
            resolved_bilingual_cfg,
            &css_zip_path,
            replace_rules,
        );
        zip.start_file(&chapter.filename, deflated_opts)
            .map_err(|e| format!("챕터 쓰기 시작 실패 ({}): {e}", chapter.filename))?;
        zip.write_all(&xhtml_bytes)
            .map_err(|e| format!("챕터 데이터 쓰기 실패 ({}): {e}", chapter.filename))?;
        written_paths.insert(chapter.filename.clone());
    }

    // 3. Write bilingual CSS if enabled
    if let Some(cfg) = &effective_bilingual {
        // Keep existing CSS if KeepCurrent and user didn't pass ApplyConfig and CSS already exists in other_entries
        let existing_css = doc
            .other_entries
            .iter()
            .find(|(name, _)| name == &css_zip_path)
            .map(|(_, bytes)| bytes.clone());
        let css_bytes = match (save_mode, existing_css) {
            (BilingualSaveMode::KeepCurrent, Some(bytes)) => bytes,
            _ => generate_bilingual_css(cfg).into_bytes(),
        };
        zip.start_file(&css_zip_path, deflated_opts)
            .map_err(|e| format!("병기 CSS 쓰기 실패: {e}"))?;
        zip.write_all(&css_bytes)
            .map_err(|e| format!("병기 CSS 데이터 쓰기 실패: {e}"))?;
        written_paths.insert(css_zip_path.clone());
    }

    // 4. Write remaining entries (OPF, NCX, CSS, images, fonts, etc.)
    for (name, data) in &doc.other_entries {
        if written_paths.contains(name) {
            continue;
        }
        // If stripping original, omit stale et_bilingual.css
        if !write_bilingual_css && name == &css_zip_path {
            continue;
        }

        let lower = name.to_ascii_lowercase();
        let processed_bytes = if lower.ends_with(".opf") {
            let opf_text = String::from_utf8_lossy(data);
            let updated = update_opf_metadata(&opf_text, write_bilingual_css);
            updated.into_bytes()
        } else if lower.ends_with(".css") {
            let css_text = String::from_utf8_lossy(data);
            let mut updated = vertical_rl_re()
                .replace_all(&css_text, "horizontal-tb")
                .into_owned();
            updated = jp_font_family_re().replace_all(&updated, "").into_owned();
            updated.into_bytes()
        } else {
            data.clone()
        };

        zip.start_file(name, deflated_opts)
            .map_err(|e| format!("리소스 쓰기 실패 ({name}): {e}"))?;
        zip.write_all(&processed_bytes)
            .map_err(|e| format!("리소스 데이터 쓰기 실패 ({name}): {e}"))?;
        written_paths.insert(name.clone());
    }

    let finished_file = zip
        .finish()
        .map_err(|e| format!("EPUB ZIP 마무리 실패: {e}"))?;
    drop(finished_file);

    if output_path.exists() {
        let _ = std::fs::remove_file(output_path);
    }
    std::fs::rename(&tmp_path, output_path)
        .map_err(|e| format!("최종 EPUB 파일 이동 실패: {e}"))?;
    Ok(())
}

fn update_opf_metadata(opf_text: &str, include_bilingual_css: bool) -> String {
    let mut text = rtl_attr_re()
        .replace_all(opf_text, r#"page-progression-direction="ltr""#)
        .into_owned();
    text = vertical_rl_re()
        .replace_all(&text, "horizontal-tb")
        .into_owned();
    text = ja_lang_re()
        .replace_all(&text, "${1}ko${2}")
        .into_owned();

    // Remove any existing et-bilingual-css item line first to avoid duplicates
    let item_line_re = Regex::new(
        r#"(?m)\s*<item[^>]*id=["']et-bilingual-css["'][^>]*/?>(\s*</item>)?"#,
    )
    .expect("valid opf item regex");
    text = item_line_re.replace_all(&text, "").into_owned();

    if include_bilingual_css {
        if let Some(close_idx) = text.find("</manifest>") {
            let insert_item = format!(
                "\n    <item id=\"{BILINGUAL_CSS_OPF_ID}\" href=\"{BILINGUAL_CSS_FILENAME}\" media-type=\"text/css\"/>\n  "
            );
            text.insert_str(close_idx, &insert_item);
        }
    }

    text
}

fn render_chapter_xhtml(
    chapter: &Chapter,
    was_bilingual_doc: bool,
    effective_bilingual: Option<&BilingualConfig>,
    save_mode: &BilingualSaveMode,
    resolved_bilingual_cfg: Option<&BilingualConfig>,
    css_zip_path: &str,
    replace_rules: &[(String, String)],
) -> Vec<u8> {
    let dom = parse_html_document(&chapter.raw_bytes);
    if !was_bilingual_doc {
        unwrap_kobospans(&dom);
    }

    let (targets, _) = collect_chapter_targets(&dom, was_bilingual_doc);
    let text_blocks: Vec<&ParagraphBlock> = chapter
        .elements
        .iter()
        .filter_map(|el| match el {
            ChapterElement::Text(p) => Some(p),
            ChapterElement::Image { .. } => None,
        })
        .collect();

    for (target, block) in targets.into_iter().zip(text_blocks) {
        apply_block_to_dom(
            &target,
            block,
            effective_bilingual,
            save_mode,
            resolved_bilingual_cfg,
            replace_rules,
        );
    }

    // Remove stale illustration captions so re-saves are idempotent
    let stale_captions: Vec<NodeRef> = dom
        .descendants()
        .filter(|n| has_class(n, CLASS_IMG_CAPTION))
        .collect();
    for cap in stale_captions {
        cap.detach();
    }

    // Re-insert illustration OCR translations after the outermost safe container
    let mut captions_by_path: HashMap<String, VecDeque<Option<String>>> = HashMap::new();
    for el in &chapter.elements {
        if let ChapterElement::Image {
            src_path,
            ocr_translation,
            ..
        } = el
        {
            captions_by_path
                .entry(src_path.clone())
                .or_default()
                .push_back(ocr_translation.clone());
        }
    }
    if captions_by_path
        .values()
        .any(|q| q.iter().any(|v| v.as_deref().is_some_and(|s| !s.trim().is_empty())))
    {
        let base_dir = posix_dirname(&chapter.filename);
        let img_nodes: Vec<(NodeRef, String)> = dom
            .descendants()
            .filter_map(|n| {
                let el = n.as_element()?;
                let tag = el.name.local.as_ref();
                if tag != "img" && tag != "image" {
                    return None;
                }
                let attrs = el.attributes.borrow();
                let raw_src = attrs
                    .get("src")
                    .or_else(|| attrs.get("xlink:href"))
                    .or_else(|| {
                        attrs
                            .map
                            .iter()
                            .find(|(k, _)| k.local.as_ref() == "href")
                            .map(|(_, v)| v.value.as_str())
                    })?;
                let decoded = urlencoding::decode(raw_src)
                    .map(|c| c.into_owned())
                    .unwrap_or_else(|_| raw_src.to_string());
                Some((n.clone(), posix_join(base_dir, &decoded)))
            })
            .collect();

        for (img_node, target_path) in img_nodes {
            let Some(queue) = captions_by_path.get_mut(&target_path) else {
                continue;
            };
            let Some(Some(caption_raw)) = queue.pop_front() else {
                continue;
            };
            let lines: Vec<String> = caption_raw
                .lines()
                .map(|l| l.trim())
                .filter(|l| !l.is_empty())
                .map(|l| {
                    let replaced = if replace_rules.is_empty() {
                        l.to_string()
                    } else {
                        apply_replace_rules(l, replace_rules)
                    };
                    format!("<p style=\"margin:0.15em 0;text-indent:0;\">{}</p>", escape_xml_text(&replaced))
                })
                .collect();
            if lines.is_empty() {
                continue;
            }
            let caption_html = format!(
                "<div class=\"{CLASS_IMG_CAPTION}\" xml:lang=\"ko\" lang=\"ko\" style=\"display:block;margin:0.4em 0 0.85em 0;padding:0.35em 0.65em;border-left:2px solid #666666;font-size:0.9em;line-height:1.5;text-indent:0;\">{}</div>",
                lines.join("")
            );
            let anchor = find_safe_image_anchor(&img_node);
            let mut prev = anchor;
            for node in parse_html_fragment(&caption_html) {
                prev.insert_after(node.clone());
                prev = node;
            }
        }
    }

    // Update <html> root attributes for Kobo/Kindle horizontal Korean rendering
    if let Ok(html_match) = dom.select_first("html") {
        let mut attrs = html_match.attributes.borrow_mut();
        attrs.insert("xmlns", "http://www.w3.org/1999/xhtml".to_string());
        attrs.insert("xml:lang", "ko".to_string());
        attrs.insert("lang", "ko".to_string());
        if let Some(cls) = attrs.get("class").map(|s| s.to_string()) {
            let filtered: Vec<&str> = cls
                .split_whitespace()
                .filter(|c| *c != "vrtl")
                .collect();
            if filtered.is_empty() {
                attrs.remove("class");
            } else {
                attrs.insert("class", filtered.join(" "));
            }
        }
    }

    // Manage <head> stylesheet link for et_bilingual.css
    if let Ok(head_match) = dom.select_first("head") {
        let head_node = head_match.as_node();
        let existing_links: Vec<NodeRef> = head_node
            .children()
            .filter(|n| {
                n.as_element()
                    .map(|el| {
                        el.name.local.as_ref().eq_ignore_ascii_case("link")
                            && el
                                .attributes
                                .borrow()
                                .get("href")
                                .map(|h| h.ends_with(BILINGUAL_CSS_FILENAME))
                                .unwrap_or(false)
                    })
                    .unwrap_or(false)
            })
            .collect();
        for link in existing_links {
            link.detach();
        }

        if effective_bilingual.is_some() {
            let rel_href = posix_relative_path(&chapter.filename, css_zip_path);
            let link_html = format!(
                "<link rel=\"stylesheet\" type=\"text/css\" href=\"{}\"/>",
                escape_xml_attr(&rel_href)
            );
            for n in parse_html_fragment(&link_html) {
                head_node.append(n);
            }
        }
    }

    let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    if let Ok(html_match) = dom.select_first("html") {
        serialize_xhtml_strict(html_match.as_node(), &mut out);
    } else {
        serialize_xhtml_strict(&dom, &mut out);
    }

    out = normalize_entities(&out);
    out = vertical_rl_re().replace_all(&out, "horizontal-tb").into_owned();
    out.into_bytes()
}

fn apply_block_to_dom(
    target: &ChapterTarget,
    block: &ParagraphBlock,
    effective_bilingual: Option<&BilingualConfig>,
    save_mode: &BilingualSaveMode,
    resolved_bilingual_cfg: Option<&BilingualConfig>,
    replace_rules: &[(String, String)],
) {
    // Combine translated sentences, preserving any outer inline HTML wrappers
    let combined_trans_raw: String = block
        .sentences
        .iter()
        .map(|s| {
            let t = s.trans.trim();
            let core = if t.is_empty()
                || t.starts_with("__DEFERRED_RETRY_")
                || t.starts_with("__MANUAL_TRANSLATION_")
            {
                s.orig_ai_html.as_str()
            } else {
                t
            };
            if s.html_prefix.is_empty() && s.html_suffix.is_empty() {
                core.to_string()
            } else {
                format!("{}{}{}", s.html_prefix, core, s.html_suffix)
            }
        })
        .collect::<Vec<_>>()
        .join(" ");

    let trans_nodes = parse_html_fragment(&combined_trans_raw);
    if !replace_rules.is_empty() {
        for n in &trans_nodes {
            apply_replace_rules_to_subtree(n, replace_rules);
        }
    }

    match effective_bilingual {
        None => {
            // Single-language output (Off or StripOriginal)
            let primary = match target {
                ChapterTarget::Single(n) => n.clone(),
                ChapterTarget::BilingualPair { first, second, .. } => {
                    second.detach();
                    first.clone()
                }
            };

            if let Some(el) = primary.as_element() {
                let mut attrs = el.attributes.borrow_mut();
                if block.orig_classes.is_empty() {
                    attrs.remove("class");
                } else {
                    attrs.insert("class", block.orig_classes.join(" "));
                }
                if let Some(id_val) = &block.orig_id_attr {
                    attrs.insert("id", id_val.clone());
                }
                attrs.insert("xml:lang", "ko".to_string());
                attrs.insert("lang", "ko".to_string());
            }
            replace_children(&primary, trans_nodes);
        }
        Some(bilingual_cfg) => {
            let preserve_ruby = resolved_bilingual_cfg
                .map(|c| c.preserve_ruby_in_orig)
                .unwrap_or(bilingual_cfg.preserve_ruby_in_orig);

            let orig_inner_html = if preserve_ruby && !block.orig_html_with_ruby.is_empty() {
                block.orig_html_with_ruby.clone()
            } else {
                escape_xml_text(&block.orig_display)
            };
            let orig_nodes = parse_html_fragment(&orig_inner_html);

            let trans_first = bilingual_cfg.mode != BilingualMode::OrigAboveTrans;

            let (first_node, second_node) = match target {
                ChapterTarget::Single(n) => {
                    let sibling = create_sibling_element(&block.tag_name);
                    n.insert_after(sibling.clone());
                    (n.clone(), sibling)
                }
                ChapterTarget::BilingualPair { first, second, .. } => {
                    (first.clone(), second.clone())
                }
            };

            let (trans_node, orig_node) = if trans_first {
                (&first_node, &second_node)
            } else {
                (&second_node, &first_node)
            };

            // Configure translation node
            if let Some(el) = trans_node.as_element() {
                let mut attrs = el.attributes.borrow_mut();
                for (k, v) in &block.orig_attrs {
                    attrs.insert(k.as_str(), v.clone());
                }
                let mut classes = block.orig_classes.clone();
                if !classes.iter().any(|c| c == CLASS_TRANS) {
                    classes.push(CLASS_TRANS.to_string());
                }
                attrs.insert("class", classes.join(" "));
                attrs.insert("xml:lang", "ko".to_string());
                attrs.insert("lang", "ko".to_string());
            }
            replace_children(trans_node, trans_nodes);

            // Configure original node
            if let Some(el) = orig_node.as_element() {
                let mut attrs = el.attributes.borrow_mut();
                attrs.insert("class", CLASS_ORIG.to_string());
                attrs.insert("xml:lang", "ja".to_string());
                attrs.insert("lang", "ja".to_string());
            }
            replace_children(orig_node, orig_nodes);

            // Prevent duplicate XML IDs: keep anchor ID ONLY on the first node in DOM order
            if let Some(el) = first_node.as_element() {
                let mut attrs = el.attributes.borrow_mut();
                if let Some(id_val) = &block.orig_id_attr {
                    attrs.insert("id", id_val.clone());
                } else {
                    attrs.remove("id");
                }
            }
            if let Some(el) = second_node.as_element() {
                el.attributes.borrow_mut().remove("id");
            }
        }
    }
    let _ = save_mode;
}

fn find_safe_image_anchor(img_node: &NodeRef) -> NodeRef {
    let mut cur = img_node.clone();
    while let Some(parent) = cur.parent() {
        let Some(el) = parent.as_element() else {
            break;
        };
        let tag = el.name.local.as_ref().to_ascii_lowercase();
        if matches!(tag.as_str(), "body" | "html" | "section" | "article" | "main") {
            break;
        }
        let must_climb = matches!(tag.as_str(), "svg" | "figure" | "picture" | "a" | "span");
        let empty_wrapper = matches!(tag.as_str(), "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
            && parent.text_contents().trim().is_empty();
        if must_climb || empty_wrapper {
            cur = parent;
        } else {
            break;
        }
    }
    cur
}

fn create_sibling_element(tag_name: &str) -> NodeRef {
    let safe_tag = match tag_name {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "div" | "li" | "p" => tag_name,
        _ => "p",
    };
    let nodes = parse_html_fragment(&format!("<{safe_tag}></{safe_tag}>"));
    nodes
        .into_iter()
        .find(|n| n.as_element().is_some())
        .unwrap_or_else(|| parse_html_fragment("<p></p>").into_iter().next().unwrap())
}

fn replace_children(parent: &NodeRef, new_children: Vec<NodeRef>) {
    let existing: Vec<NodeRef> = parent.children().collect();
    for child in existing {
        child.detach();
    }
    for child in new_children {
        parent.append(child);
    }
}

fn apply_replace_rules_to_subtree(root: &NodeRef, rules: &[(String, String)]) {
    for node in root.inclusive_descendants() {
        if let Some(text_cell) = node.as_text() {
            let mut txt = text_cell.borrow_mut();
            let updated = apply_replace_rules(&txt, rules);
            if updated != *txt {
                *txt = updated;
            }
        }
    }
}

fn serialize_xhtml_strict(node: &NodeRef, out: &mut String) {
    match node.data() {
        NodeData::Document(_) | NodeData::DocumentFragment => {
            for child in node.children() {
                serialize_xhtml_strict(&child, out);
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
            let mut seen_attr_names: HashSet<String> = HashSet::with_capacity(attrs.map.len());
            for (k, v) in &attrs.map {
                let local_name = k.local.as_ref();
                let full_name = if let Some(prefix) = &v.prefix {
                    format!("{}:{local_name}", prefix.as_ref())
                } else {
                    local_name.to_string()
                };
                if !seen_attr_names.insert(full_name.clone()) {
                    continue;
                }
                out.push(' ');
                out.push_str(&full_name);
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
                    serialize_xhtml_strict(&child, out);
                }
                out.push_str("</");
                out.push_str(tag);
                out.push('>');
            }
        }
    }
}

fn normalize_entities(s: &str) -> String {
    s.replace("&horbar;", "―")
        .replace("&boxh;", "─")
        .replace("&mdash;", "—")
        .replace("&nbsp;", "\u{00A0}")
}
