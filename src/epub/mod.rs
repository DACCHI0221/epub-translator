pub mod bilingual;
pub mod parser;
pub mod reader;
pub mod writer;

use crate::models::{BilingualConfig, BilingualSaveMode, EpubDocument};
use std::path::Path;

pub fn load_epub(path: &Path, is_edit_mode: bool) -> Result<EpubDocument, String> {
    let raw = reader::read_epub_archive(path)?;
    parser::parse_epub_document(path, raw, is_edit_mode)
}

pub fn save_epub(
    doc: &EpubDocument,
    output_path: &Path,
    bilingual_mode: &BilingualSaveMode,
    replace_rules: &[(String, String)],
) -> Result<(), String> {
    let resolved_bilingual: Option<&BilingualConfig> = match bilingual_mode {
        BilingualSaveMode::KeepCurrent => None,
        BilingualSaveMode::ApplyConfig(cfg) => Some(cfg),
        BilingualSaveMode::StripOriginal => None,
    };
    writer::write_epub_document(
        doc,
        output_path,
        bilingual_mode,
        resolved_bilingual,
        replace_rules,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::epub::bilingual::{BILINGUAL_CSS_FILENAME, CLASS_ORIG, CLASS_TRANS};
    use crate::models::{BilingualMode, ChapterElement, SentenceStatus};
    use std::collections::HashSet;
    use std::io::Read;
    use zip::CompressionMethod;
    use zip::ZipArchive;

    fn sample_epub_path(filename: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join(filename)
    }

    fn verify_epub_zip_and_strict_xml(epub_path: &Path, expect_bilingual: bool) {
        let f = std::fs::File::open(epub_path).unwrap();
        let mut archive = ZipArchive::new(f).unwrap();
        assert!(!archive.is_empty(), "EPUB archive must not be empty");

        // 1. Entry #0 MUST be mimetype with Stored compression
        {
            let mut first = archive.by_index(0).unwrap();
            assert_eq!(first.name(), "mimetype");
            assert_eq!(first.compression(), CompressionMethod::Stored);
            let mut buf = Vec::new();
            first.read_to_end(&mut buf).unwrap();
            assert_eq!(buf, b"application/epub+zip");
        }

        let mut saw_bilingual_css = false;
        let mut saw_ruby_in_orig = false;

        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            let name = entry.name().to_string();
            if entry.is_dir() {
                continue;
            }
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            let text = String::from_utf8_lossy(&bytes);

            if name.ends_with(BILINGUAL_CSS_FILENAME) {
                saw_bilingual_css = true;
            }

            if name.ends_with(".opf") {
                let opf_doc = roxmltree::Document::parse(&text)
                    .unwrap_or_else(|e| panic!("OPF XML invalid in {name}: {e}"));
                assert!(
                    !text.contains(r#"page-progression-direction="rtl""#),
                    "OPF must convert rtl to ltr"
                );
                let has_ko = opf_doc.descendants().any(|n| {
                    n.is_element()
                        && n.tag_name().name().eq_ignore_ascii_case("language")
                        && n.text() == Some("ko")
                });
                assert!(has_ko, "OPF dc:language must be ko");
                if expect_bilingual {
                    assert!(text.contains(BILINGUAL_CSS_FILENAME));
                } else {
                    assert!(!text.contains(BILINGUAL_CSS_FILENAME));
                }
            }

            if name.ends_with(".xhtml") || name.ends_with(".html") || name.ends_with(".htm") {
                let xml_doc = roxmltree::Document::parse(&text).unwrap_or_else(|e| {
                    panic!("Strict XML parse failed in {name}: {e}\nSnippet:\n{}", &text[..text.len().min(600)])
                });
                assert!(
                    !text.contains("vertical-rl"),
                    "XHTML {name} must not contain vertical-rl"
                );

                // Check for duplicate IDs in XML
                let mut seen_ids = HashSet::new();
                for node in xml_doc.descendants() {
                    if let Some(id_val) = node.attribute("id") {
                        assert!(
                            seen_ids.insert(id_val.to_string()),
                            "Duplicate id='{id_val}' found in {name}"
                        );
                    }
                    if let Some(cls) = node.attribute("class") {
                        if cls.split_whitespace().any(|c| c == CLASS_ORIG)
                            && node
                                .descendants()
                                .any(|d| d.is_element() && d.tag_name().name() == "ruby")
                        {
                            saw_ruby_in_orig = true;
                        }
                    }
                }
            }
        }

        assert_eq!(saw_bilingual_css, expect_bilingual);
        if expect_bilingual {
            assert!(
                saw_ruby_in_orig,
                "Expected <ruby> furigana to be preserved inside .{CLASS_ORIG}"
            );
        }
    }

    fn create_synthetic_kobo_epub(path: &Path) {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::ZipWriter;

        let f = std::fs::File::create(path).unwrap();
        let mut w = ZipWriter::new(f);
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        w.start_file("mimetype", stored).unwrap();
        w.write_all(b"application/epub+zip").unwrap();

        w.start_file("META-INF/container.xml", deflated).unwrap();
        w.write_all(
            br#"<?xml version="1.0" encoding="utf-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#,
        )
        .unwrap();

        w.start_file("content.opf", deflated).unwrap();
        w.write_all(
            br#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="uuid_id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:language>ja</dc:language>
    <dc:title>Test Book</dc:title>
  </metadata>
  <manifest>
    <item id="p1" href="item/xhtml/p-001.xhtml" media-type="application/xhtml+xml"/>
    <item id="css" href="stylesheet.css" media-type="text/css"/>
  </manifest>
  <spine page-progression-direction="rtl">
    <itemref idref="p1"/>
  </spine>
</package>"#,
        )
        .unwrap();

        w.start_file("stylesheet.css", deflated).unwrap();
        w.write_all(b".vrtl { writing-mode: vertical-rl; font-family: serif-ja, serif; }")
            .unwrap();

        w.start_file("item/xhtml/p-001.xhtml", deflated).unwrap();
        w.write_all(
            r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="ja" class="vrtl">
<head>
  <title>Chapter 1</title>
  <link rel="stylesheet" type="text/css" href="../../stylesheet.css"/>
</head>
<body>
  <p class="calibre4" id="toc-001"><span class="kobospan" id="kobo.1.1">第1章</span><ruby class="calibre3">廃墟<rt>はいきょ</rt></ruby></p>
  <p class="calibre4"><span class="kobospan" id="kobo.2.1">「ここから先は自己責任です。」</span></p>
</body>
</html>"#.as_bytes(),
        )
        .unwrap();
        w.finish().unwrap();
    }

    #[test]
    fn test_kobo_kindle_bilingual_and_roundtrip_edit() {
        let tmp_dir = std::env::temp_dir().join("epub_translator_roundtrip_test");
        let _ = std::fs::create_dir_all(&tmp_dir);
        let synthetic_src = tmp_dir.join("synthetic_kobo.epub");
        create_synthetic_kobo_epub(&synthetic_src);
        let src = synthetic_src;

        // 1. Load source in translate mode & assign Korean translations (preserving a marker word)
        let mut doc = load_epub(&src, false).expect("load source epub");
        let mut translated_count = 0usize;
        for ch in &mut doc.chapters {
            for el in &mut ch.elements {
                if let ChapterElement::Text(p) = el {
                    for s in &mut p.sentences {
                        s.trans = format!("테스트번역문 엠마 {}", translated_count);
                        s.status = SentenceStatus::Completed;
                        translated_count += 1;
                    }
                }
            }
        }
        assert!(translated_count >= 2);

        // 2. Save as Bilingual (TransAboveOrig)
        let bilingual_out = tmp_dir.join("out_bilingual.epub");
        let cfg = BilingualConfig {
            mode: BilingualMode::TransAboveOrig,
            orig_font_size_em: 0.85,
            orig_color_hex: "#666666".to_string(),
            preserve_ruby_in_orig: true,
        };
        save_epub(
            &doc,
            &bilingual_out,
            &BilingualSaveMode::ApplyConfig(cfg.clone()),
            &[],
        )
        .expect("save bilingual epub");
        verify_epub_zip_and_strict_xml(&bilingual_out, true);

        // 3. Reload bilingual EPUB in edit mode
        let mut reloaded = load_epub(&bilingual_out, true).expect("reload bilingual epub");
        assert_eq!(reloaded.detected_bilingual, Some(BilingualMode::TransAboveOrig));

        // Ensure original Japanese ruby display was recovered separately from translation
        let mut found_pair_with_ruby = false;
        for ch in &reloaded.chapters {
            for el in &ch.elements {
                if let ChapterElement::Text(p) = el {
                    if p.is_bilingual_pair && p.orig_html_with_ruby.contains("<ruby") {
                        found_pair_with_ruby = true;
                        assert!(p.sentences[0].trans.contains("엠마"));
                    }
                }
            }
        }
        assert!(found_pair_with_ruby, "Reloaded bilingual pairs should preserve <ruby> in orig");

        // 4. Save edited with word replacement rule & flip order to OrigAboveTrans
        let flipped_out = tmp_dir.join("out_flipped.epub");
        let flipped_cfg = BilingualConfig {
            mode: BilingualMode::OrigAboveTrans,
            ..cfg
        };
        save_epub(
            &reloaded,
            &flipped_out,
            &BilingualSaveMode::ApplyConfig(flipped_cfg),
            &[("엠마".to_string(), "에마".to_string())],
        )
        .expect("save flipped bilingual");
        verify_epub_zip_and_strict_xml(&flipped_out, true);

        let reloaded_flipped = load_epub(&flipped_out, true).expect("reload flipped");
        assert_eq!(
            reloaded_flipped.detected_bilingual,
            Some(BilingualMode::OrigAboveTrans)
        );
        let mut saw_replaced = false;
        for ch in &reloaded_flipped.chapters {
            for el in &ch.elements {
                if let ChapterElement::Text(p) = el {
                    if p.is_bilingual_pair && p.sentences[0].trans.contains("에마") {
                        saw_replaced = true;
                        assert!(!p.orig_display.contains("에마"));
                    }
                }
            }
        }
        assert!(saw_replaced, "Replacement rule must apply to translation text");

        // 5. Strip original and verify clean single-language EPUB
        reloaded = reloaded_flipped;
        let stripped_out = tmp_dir.join("out_stripped.epub");
        save_epub(
            &reloaded,
            &stripped_out,
            &BilingualSaveMode::StripOriginal,
            &[],
        )
        .expect("save stripped");
        verify_epub_zip_and_strict_xml(&stripped_out, false);

        let reloaded_stripped = load_epub(&stripped_out, true).expect("reload stripped");
        assert_eq!(reloaded_stripped.detected_bilingual, None);
        let _ = (CLASS_TRANS, std::fs::remove_dir_all(&tmp_dir));
    }

    #[test]
    fn test_second_sample_epub_strict_xml() {
        let tmp_dir = std::env::temp_dir().join("epub_translator_kaguya_test");
        let _ = std::fs::create_dir_all(&tmp_dir);
        let src = sample_epub_path("초 카구야 공주!.epub");
        let fallback_src = tmp_dir.join("fallback_kaguya.epub");
        let src_to_use = if src.exists() {
            src
        } else {
            create_synthetic_kobo_epub(&fallback_src);
            fallback_src
        };

        let mut doc = load_epub(&src_to_use, false).expect("load kaguya epub");
        for ch in &mut doc.chapters {
            for el in &mut ch.elements {
                if let ChapterElement::Text(p) = el {
                    for s in &mut p.sentences {
                        s.trans = "카구야 번역 테스트".to_string();
                        s.status = SentenceStatus::Completed;
                    }
                }
            }
        }
        let out = tmp_dir.join("kaguya_bilingual.epub");
        let cfg = BilingualConfig {
            mode: BilingualMode::TransAboveOrig,
            ..BilingualConfig::default()
        };
        save_epub(&doc, &out, &BilingualSaveMode::ApplyConfig(cfg), &[])
            .expect("save kaguya bilingual");

        let f = std::fs::File::open(&out).unwrap();
        let mut archive = ZipArchive::new(f).unwrap();
        assert_eq!(archive.by_index(0).unwrap().name(), "mimetype");
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().to_string();
            if name.ends_with(".xhtml") || name.ends_with(".opf") {
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                let text = String::from_utf8_lossy(&bytes);
                roxmltree::Document::parse(&text)
                    .unwrap_or_else(|e| panic!("XML error in {name}: {e}"));
            }
        }

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn test_edit_mode_strips_raw_html_wrappers_and_preserves_on_save() {
        let tmp_dir = std::env::temp_dir().join("epub_translator_wrapper_test");
        let _ = std::fs::create_dir_all(&tmp_dir);
        let epub_in = tmp_dir.join("toc_wrapped.epub");

        {
            use std::io::Write;
            use zip::write::SimpleFileOptions;
            use zip::ZipWriter;
            let f = std::fs::File::create(&epub_in).unwrap();
            let mut w = ZipWriter::new(f);
            let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            let deflated =
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            w.start_file("mimetype", stored).unwrap();
            w.write_all(b"application/epub+zip").unwrap();
            w.start_file("META-INF/container.xml", deflated).unwrap();
            w.write_all(
                br#"<?xml version="1.0" encoding="utf-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#,
            )
            .unwrap();
            w.start_file("content.opf", deflated).unwrap();
            w.write_all(
                br#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="uuid_id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:language>ko</dc:language></metadata>
  <manifest><item id="c22" href="c22.xhtml" media-type="application/xhtml+xml"/></manifest>
  <spine><itemref idref="c22"/></spine>
</package>"#,
            )
            .unwrap();
            w.start_file("c22.xhtml", deflated).unwrap();
            w.write_all(
                r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<head><title>TOC</title></head>
<body>
  <p><span id="page_7" class="calibre"></span><span class="class_s4wb">CONTENTS</span></p>
  <p><a href="c34.xhtml" class="class_s4wb">序章 影</a></p>
</body>
</html>"#
                    .as_bytes(),
            )
            .unwrap();
            w.finish().unwrap();
        }

        let mut doc = load_epub(&epub_in, true).expect("load wrapped epub");
        let ch = &mut doc.chapters[0];
        let mut texts = Vec::new();
        for el in &mut ch.elements {
            if let ChapterElement::Text(p) = el {
                for s in &mut p.sentences {
                    texts.push(s.trans.clone());
                    if s.trans == "序章 影" {
                        s.trans = "프롤로그 그림자".to_string();
                    }
                }
            }
        }
        assert_eq!(texts, vec!["CONTENTS".to_string(), "序章 影".to_string()]);

        let epub_out = tmp_dir.join("toc_wrapped_out.epub");
        save_epub(&doc, &epub_out, &BilingualSaveMode::KeepCurrent, &[])
            .expect("save wrapped epub");

        let f = std::fs::File::open(&epub_out).unwrap();
        let mut archive = ZipArchive::new(f).unwrap();
        let mut xhtml_entry = archive.by_name("c22.xhtml").unwrap();
        let mut xhtml_text = String::new();
        xhtml_entry.read_to_string(&mut xhtml_text).unwrap();
        roxmltree::Document::parse(&xhtml_text).expect("valid strict xml");
        assert!(xhtml_text.contains(r#"<a href="c34.xhtml" class="class_s4wb">프롤로그 그림자</a>"#));
        assert!(xhtml_text.contains(r#"<span id="page_7" class="calibre"></span>"#));

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn test_illustration_caption_roundtrip_and_strict_xml() {
        let tmp_dir = std::env::temp_dir().join("epub_translator_img_caption_test");
        let _ = std::fs::create_dir_all(&tmp_dir);
        let epub_in = tmp_dir.join("illus.epub");

        {
            use std::io::Write;
            use zip::write::SimpleFileOptions;
            use zip::ZipWriter;
            let f = std::fs::File::create(&epub_in).unwrap();
            let mut w = ZipWriter::new(f);
            let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            let deflated =
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            w.start_file("mimetype", stored).unwrap();
            w.write_all(b"application/epub+zip").unwrap();
            w.start_file("META-INF/container.xml", deflated).unwrap();
            w.write_all(
                br#"<?xml version="1.0" encoding="utf-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#,
            )
            .unwrap();
            w.start_file("content.opf", deflated).unwrap();
            w.write_all(
                br#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="uuid_id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:language>ja</dc:language></metadata>
  <manifest>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="img1" href="img1.png" media-type="image/png"/>
  </manifest>
  <spine><itemref idref="c1"/></spine>
</package>"#,
            )
            .unwrap();
            w.start_file("img1.png", deflated).unwrap();
            w.write_all(&[137, 80, 78, 71, 13, 10, 26, 10]).unwrap();
            w.start_file("c1.xhtml", deflated).unwrap();
            w.write_all(
                r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:xlink="http://www.w3.org/1999/xlink">
<head><title>Illus</title></head>
<body>
  <p><img src="img1.png" alt="ill"/></p>
  <div class="svg_wrap"><svg viewBox="0 0 100 100"><image xlink:href="img1.png" width="100" height="100"/></svg></div>
  <p>本文です。</p>
</body>
</html>"#
                    .as_bytes(),
            )
            .unwrap();
            w.finish().unwrap();
        }

        let mut doc = load_epub(&epub_in, false).expect("load illus epub");
        let mut img_idx = 0usize;
        for el in &mut doc.chapters[0].elements {
            match el {
                ChapterElement::Image { ocr_translation, .. } => {
                    *ocr_translation = Some(if img_idx == 0 {
                        "첫번째 삽화 번역\n둘째 줄".to_string()
                    } else {
                        "SVG 삽화 번역".to_string()
                    });
                    img_idx += 1;
                }
                ChapterElement::Text(p) => {
                    for s in &mut p.sentences {
                        s.trans = "본문입니다.".to_string();
                        s.status = SentenceStatus::Completed;
                    }
                }
            }
        }
        assert_eq!(img_idx, 2);

        let out1 = tmp_dir.join("illus_out1.epub");
        save_epub(
            &doc,
            &out1,
            &BilingualSaveMode::ApplyConfig(BilingualConfig::default()),
            &[],
        )
        .expect("save illus 1");

        let f = std::fs::File::open(&out1).unwrap();
        let mut archive = ZipArchive::new(f).unwrap();
        let mut xhtml = String::new();
        archive.by_name("c1.xhtml").unwrap().read_to_string(&mut xhtml).unwrap();
        let parsed_xml = roxmltree::Document::parse(&xhtml).expect("strict XML valid");
        for node in parsed_xml.descendants() {
            if node.attribute("class").is_some_and(|c| c == crate::epub::bilingual::CLASS_IMG_CAPTION)
            {
                let parent = node.parent().unwrap();
                assert_ne!(parent.tag_name().name(), "svg", "caption must not be inside <svg>");
                assert_ne!(parent.tag_name().name(), "p", "caption must not be inside <p>");
            }
        }
        assert_eq!(xhtml.matches(crate::epub::bilingual::CLASS_IMG_CAPTION).count(), 2);

        // Reload and verify ocr_translation is preserved and not treated as text block
        let reloaded = load_epub(&out1, true).expect("reload illus");
        let caps: Vec<Option<String>> = reloaded.chapters[0]
            .elements
            .iter()
            .filter_map(|el| match el {
                ChapterElement::Image { ocr_translation, .. } => Some(ocr_translation.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            caps,
            vec![
                Some("첫번째 삽화 번역\n둘째 줄".to_string()),
                Some("SVG 삽화 번역".to_string()),
            ]
        );
        let text_count = reloaded.chapters[0]
            .elements
            .iter()
            .filter(|el| matches!(el, ChapterElement::Text(_)))
            .count();
        assert_eq!(text_count, 1, "captions must not be collected as text blocks");

        // Save again and confirm idempotency (still exactly 2 captions)
        let out2 = tmp_dir.join("illus_out2.epub");
        save_epub(&reloaded, &out2, &BilingualSaveMode::StripOriginal, &[])
            .expect("save illus 2");
        let f2 = std::fs::File::open(&out2).unwrap();
        let mut archive2 = ZipArchive::new(f2).unwrap();
        let mut xhtml2 = String::new();
        archive2.by_name("c1.xhtml").unwrap().read_to_string(&mut xhtml2).unwrap();
        roxmltree::Document::parse(&xhtml2).expect("strict XML valid on re-save");
        assert_eq!(xhtml2.matches(crate::epub::bilingual::CLASS_IMG_CAPTION).count(), 2);

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
