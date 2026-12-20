//! Word documents (Pixo 2's DocDocx.cs): the first "# " heading is the document's title (Title style, a line under
//! it), the others real Heading 1-3 styles (the navigation pane and a table of contents work); real bullet and
//! numbered lists (Word's own numbering, nested up to three levels, each numbered list counting from its own start);
//! tables in a clean style (a navy header that repeats on every page, light bands, numbers right-aligned, a bold total
//! row); clickable links; quotes with a bar; code in a grey box; page breaks; "Page X of Y" in the footer. Calibri,
//! A4, 2.3 cm margins.

use crate::md::*;
use crate::text;

const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// Text with tabs as real tabs.
fn text_xml(t: &str) -> String {
    t.split('\t').map(|p| format!("<w:t xml:space=\"preserve\">{}</w:t>", x(p))).collect::<Vec<_>>().join("<w:tab/>")
}

fn runs_xml(links: &mut Vec<String>, text: &str, force_bold: bool) -> String {
    let mut sb = String::new();
    for run in runs(text) {
        let mut rpr = String::new();
        if run.link.is_some() {
            rpr += "<w:rStyle w:val=\"Hyperlink\"/>";
        }
        if run.code {
            rpr += "<w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:cs=\"Consolas\"/>";
        }
        if run.bold || force_bold {
            rpr += "<w:b/><w:bCs/>";
        }
        if run.italic {
            rpr += "<w:i/><w:iCs/>";
        }
        if run.code {
            rpr += "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F1F3F6\"/>";
        }
        let r = format!("<w:r>{}{}</w:r>", if rpr.is_empty() { String::new() } else { format!("<w:rPr>{rpr}</w:rPr>") }, text_xml(&run.text));
        match run.link {
            Some(link) => {
                links.push(link);
                sb += &format!("<w:hyperlink r:id=\"rIdL{}\" w:history=\"1\">{r}</w:hyperlink>", links.len());
            }
            None => sb += &r,
        }
    }
    sb
}

fn p(style: &str, inner: &str, extra: &str) -> String {
    format!("<w:p><w:pPr><w:pStyle w:val=\"{style}\"/>{extra}</w:pPr>{inner}</w:p>")
}

pub(crate) fn docx(md: &str, fallback_title: &str) -> Result<Vec<u8>, String> {
    let blocks = parse(md);
    // Keep wide comparison tables editable and legible on an A4 landscape page.
    let wide = blocks.iter().any(|b| b.rows.iter().any(|row| row.len() >= 7));
    let width = if wide { 14230 } else { 9298 };
    let mut body = String::new();
    let mut links: Vec<String> = Vec::new();
    let mut nums: Vec<i64> = Vec::new(); // the start of each numbered list (a w:num each)
    let (mut title_done, mut just_title) = (false, false);
    let mut list_num = 0;
    let mut prev: Option<Kind> = None;

    for b in &blocks {
        match b.kind {
            Kind::Heading if b.level == 1 && !title_done && prev.is_none() => {
                body += &p("Title", &runs_xml(&mut links, &b.text, false), "");
                title_done = true;
            }
            Kind::Heading => {
                let mut level = (b.level as i64 - i64::from(title_done)).clamp(1, 3);
                if b.level == 1 && title_done {
                    level = 1;
                }
                body += &p(&format!("Heading{level}"), &runs_xml(&mut links, &b.text, false), "");
            }
            Kind::Paragraph => {
                // a short line right under the title reads as its subtitle
                if just_title && text::len(&b.text) < 140 && !b.text.contains('\n') {
                    body += &p("Subtitle", &runs_xml(&mut links, &b.text, false), "");
                } else {
                    let lines: Vec<String> = b.text.split('\n').map(|l| runs_xml(&mut links, l, false)).collect();
                    body += &p("Normal", &lines.join("<w:r><w:br/></w:r>"), "");
                }
            }
            Kind::Bullet => {
                body += &p("ListParagraph", &runs_xml(&mut links, &b.text, false), &format!("<w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"1\"/></w:numPr>", b.level.min(2)));
            }
            Kind::Number => {
                // a new list (not continuing one, nor a sub-list inside bullets) counts from its own start
                if prev != Some(Kind::Number) && !(prev == Some(Kind::Bullet) && b.level > 0) || list_num == 0 {
                    nums.push(b.num.max(1));
                    list_num = nums.len() + 1;
                }
                body += &p("ListParagraph", &runs_xml(&mut links, &b.text, false), &format!("<w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"{list_num}\"/></w:numPr>", b.level.min(2)));
            }
            Kind::Quote => body += &p("Quote", &runs_xml(&mut links, &b.text, false), ""),
            Kind::Code => {
                let lines: Vec<&str> = b.text.split('\n').collect();
                for (i, line) in lines.iter().enumerate() {
                    body += &p("Code", &format!("<w:r>{}</w:r>", text_xml(if line.is_empty() { " " } else { line })), if i == lines.len() - 1 { "<w:spacing w:after=\"200\"/>" } else { "" });
                }
            }
            Kind::Rule => body += &format!("<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" w:color=\"{RULE}\"/></w:pBdr><w:spacing w:after=\"200\"/></w:pPr></w:p>"),
            Kind::PageBreak => body += "<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>",
            Kind::Table => {
                if !b.rows.is_empty() {
                    body += &table_xml(&b.rows, b.align.as_deref(), &mut links, width);
                    body += "<w:p><w:pPr><w:spacing w:after=\"120\"/></w:pPr></w:p>";
                }
            }
        }
        just_title = prev.is_none() && b.kind == Kind::Heading && b.level == 1;
        prev = Some(b.kind);
    }
    if body.is_empty() {
        body += "<w:p/>";
    }

    let page_size = if wide { "<w:pgSz w:w=\"16838\" w:h=\"11906\" w:orient=\"landscape\"/>" } else { "<w:pgSz w:w=\"11906\" w:h=\"16838\"/>" };
    let document = format!(
        "{XML_HEAD}<w:document xmlns:w=\"{W_NS}\" xmlns:r=\"{REL_NS}\"><w:body>{body}<w:sectPr><w:footerReference w:type=\"default\" r:id=\"rIdFooter\"/>{page_size}<w:pgMar w:top=\"1304\" w:right=\"1304\" w:bottom=\"1304\" w:left=\"1304\" w:header=\"624\" w:footer=\"567\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>"
    );

    let mut rels = format!(
        "{XML_HEAD}{RELS_OPEN}<Relationship Id=\"rIdStyles\" Type=\"{REL_NS}/styles\" Target=\"styles.xml\"/><Relationship Id=\"rIdNumbering\" Type=\"{REL_NS}/numbering\" Target=\"numbering.xml\"/><Relationship Id=\"rIdSettings\" Type=\"{REL_NS}/settings\" Target=\"settings.xml\"/><Relationship Id=\"rIdFooter\" Type=\"{REL_NS}/footer\" Target=\"footer1.xml\"/>"
    );
    for (i, link) in links.iter().enumerate() {
        rels += &format!("<Relationship Id=\"rIdL{}\" Type=\"{REL_NS}/hyperlink\" Target=\"{}\" TargetMode=\"External\"/>", i + 1, x(link));
    }
    rels += "</Relationships>";

    let title = title_of(&blocks, fallback_title);
    let part = |name: &str, kind: &str| format!("<Override PartName=\"/word/{name}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml\"/>");
    let mut parts = Parts::default();
    parts.set(
        "[Content_Types].xml",
        format!("{XML_HEAD}{TYPES_HEAD}{}{}{}{}{}{CORE_TYPE}</Types>", part("document", "document.main"), part("styles", "styles"), part("numbering", "numbering"), part("settings", "settings"), part("footer1", "footer")),
    );
    parts.set("_rels/.rels", format!("{XML_HEAD}{RELS_OPEN}<Relationship Id=\"rId1\" Type=\"{REL_NS}/officeDocument\" Target=\"word/document.xml\"/>{CORE_REL}</Relationships>"));
    parts.set("docProps/core.xml", core_props(&title));
    parts.set("word/_rels/document.xml.rels", rels);
    parts.set("word/document.xml", document);
    parts.set("word/styles.xml", styles());
    parts.set("word/numbering.xml", numbering(&nums));
    parts.set(
        "word/settings.xml",
        format!("{XML_HEAD}<w:settings xmlns:w=\"{W_NS}\"><w:defaultTabStop w:val=\"720\"/><w:characterSpacingControl w:val=\"doNotCompress\"/><w:compat><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat></w:settings>"),
    );
    parts.set("word/footer1.xml", footer(&title, width));
    parts.zip()
}

fn table_xml(rows: &[Vec<String>], align: Option<&[char]>, links: &mut Vec<String>, width: i64) -> String {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let cell_plain = |r: &Vec<String>, c: usize| r.get(c).map(|t| plain(t)).unwrap_or_default();
    // columns as wide as their content asks (within reason), within the available text width
    let want: Vec<f64> = (0..cols).map(|c| rows.iter().map(|r| text::len(&cell_plain(r, c))).max().unwrap_or(0).clamp(4, 40) as f64 + 2.0).collect();
    let sum: f64 = want.iter().sum();
    let grid: Vec<i64> = want.iter().map(|w| (width as f64 * w / sum) as i64).collect();
    let numeric: Vec<bool> = (0..cols)
        .map(|c| {
            let filled: Vec<&String> = rows.iter().skip(1).filter_map(|r| r.get(c)).filter(|t| !plain(t).trim().is_empty()).collect();
            !filled.is_empty() && filled.iter().all(|t| looks_numeric(t))
        })
        .collect();
    let mut sb = String::from("<w:tbl><w:tblPr><w:tblStyle w:val=\"PixoTable\"/><w:tblW w:w=\"5000\" w:type=\"pct\"/><w:tblLayout w:type=\"autofit\"/><w:tblLook w:val=\"04A0\" w:firstRow=\"1\" w:lastRow=\"0\" w:firstColumn=\"0\" w:lastColumn=\"0\" w:noHBand=\"0\" w:noVBand=\"1\"/></w:tblPr><w:tblGrid>");
    for g in &grid {
        sb += &format!("<w:gridCol w:w=\"{g}\"/>");
    }
    sb += "</w:tblGrid>";
    for (r, row) in rows.iter().enumerate() {
        let total = r > 0 && is_total_row(row);
        sb += "<w:tr>";
        sb += if r == 0 { "<w:trPr><w:cantSplit/><w:tblHeader/></w:trPr>" } else { "<w:trPr><w:cantSplit/></w:trPr>" };
        for c in 0..cols {
            let cell = row.get(c).map_or("", String::as_str);
            let a = match align.and_then(|a| a.get(c)) {
                Some(&a) if a != 'l' => a,
                _ if numeric[c] => 'r',
                _ => 'l',
            };
            let jc = match a {
                'r' => "<w:jc w:val=\"right\"/>",
                'c' => "<w:jc w:val=\"center\"/>",
                _ => "",
            };
            let mut tc_pr = format!("<w:tcW w:w=\"{}\" w:type=\"dxa\"/>", grid[c]);
            if total {
                tc_pr += &format!("<w:tcBorders><w:top w:val=\"single\" w:sz=\"12\" w:space=\"0\" w:color=\"{ACCENT2}\"/></w:tcBorders><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"E3E9F3\"/>");
            }
            sb += &format!("<w:tc><w:tcPr>{tc_pr}<w:vAlign w:val=\"center\"/></w:tcPr><w:p><w:pPr><w:spacing w:before=\"0\" w:after=\"0\"/>{jc}</w:pPr>{}</w:p></w:tc>", runs_xml(links, cell, total));
        }
        sb += "</w:tr>";
    }
    sb + "</w:tbl>"
}

fn numbering(starts: &[i64]) -> String {
    let lvl = |i: u32, fmt: &str, text: &str, left: u32, font: Option<&str>| {
        format!(
            "<w:lvl w:ilvl=\"{i}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{fmt}\"/><w:lvlText w:val=\"{text}\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{left}\" w:hanging=\"360\"/></w:pPr><w:rPr>{}<w:color w:val=\"{ACCENT2}\"/></w:rPr></w:lvl>",
            font.map(|f| format!("<w:rFonts w:ascii=\"{f}\" w:hAnsi=\"{f}\" w:hint=\"default\"/>")).unwrap_or_default()
        )
    };
    let c = Some("Calibri");
    let mut sb = format!("{XML_HEAD}<w:numbering xmlns:w=\"{W_NS}\">");
    sb += &format!("<w:abstractNum w:abstractNumId=\"0\"><w:multiLevelType w:val=\"hybridMultilevel\"/>{}{}{}</w:abstractNum>", lvl(0, "bullet", "•", 720, c), lvl(1, "bullet", "◦", 1440, c), lvl(2, "bullet", "▪", 2160, c));
    sb += &format!("<w:abstractNum w:abstractNumId=\"1\"><w:multiLevelType w:val=\"hybridMultilevel\"/>{}{}{}</w:abstractNum>", lvl(0, "decimal", "%1.", 720, None), lvl(1, "lowerLetter", "%2.", 1440, None), lvl(2, "lowerRoman", "%3.", 2160, None));
    sb += "<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>";
    for (i, start) in starts.iter().enumerate() {
        sb += &format!("<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"1\"/><w:lvlOverride w:ilvl=\"0\"><w:startOverride w:val=\"{start}\"/></w:lvlOverride></w:num>", i + 2);
    }
    sb + "</w:numbering>"
}

fn field(code: &str, shown: &str) -> String {
    const RPR: &str = "<w:rPr><w:color w:val=\"8A8F98\"/><w:sz w:val=\"18\"/></w:rPr>";
    format!("<w:r>{RPR}<w:fldChar w:fldCharType=\"begin\"/></w:r><w:r>{RPR}<w:instrText xml:space=\"preserve\"> {code} </w:instrText></w:r><w:r>{RPR}<w:fldChar w:fldCharType=\"separate\"/></w:r><w:r>{RPR}<w:t>{shown}</w:t></w:r><w:r>{RPR}<w:fldChar w:fldCharType=\"end\"/></w:r>")
}

fn footer(title: &str, width: i64) -> String {
    let title = if title.encode_utf16().count() > 52 { format!("{}…", text::prefix(title, 48)) } else { title.to_string() };
    format!(
        "{XML_HEAD}<w:ftr xmlns:w=\"{W_NS}\"><w:p><w:pPr><w:pBdr><w:top w:val=\"single\" w:sz=\"5\" w:space=\"7\" w:color=\"D8DFE8\"/></w:pBdr><w:tabs><w:tab w:val=\"right\" w:pos=\"{width}\"/></w:tabs><w:spacing w:after=\"0\"/></w:pPr>\
<w:r><w:rPr><w:color w:val=\"536277\"/><w:sz w:val=\"18\"/></w:rPr><w:t>{}</w:t><w:tab/></w:r>{}<w:r><w:rPr><w:color w:val=\"8A8F98\"/><w:sz w:val=\"18\"/></w:rPr><w:t xml:space=\"preserve\"> / </w:t></w:r>{}</w:p></w:ftr>",
        x(&title),
        field("PAGE", "1"),
        field("NUMPAGES", "1")
    )
}

fn heading(n: u32, size: u32, color: &str, before: u32, after: u32) -> String {
    format!(
        "<w:style w:type=\"paragraph\" w:styleId=\"Heading{n}\"><w:name w:val=\"heading {n}\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:uiPriority w:val=\"9\"/><w:qFormat/>\
<w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before=\"{before}\" w:after=\"{after}\" w:line=\"259\" w:lineRule=\"auto\"/><w:outlineLvl w:val=\"{}\"/></w:pPr>\
<w:rPr><w:b/><w:bCs/><w:color w:val=\"{color}\"/><w:sz w:val=\"{size}\"/><w:szCs w:val=\"{size}\"/></w:rPr></w:style>",
        n - 1
    )
}

fn styles() -> String {
    let side = |name: &str| format!("<w:{name} w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"{RULE}\"/>");
    [
        format!("{XML_HEAD}<w:styles xmlns:w=\"{W_NS}\">"),
        "<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:eastAsia=\"Calibri\" w:cs=\"Calibri\"/>".into(),
        format!("<w:color w:val=\"{INK}\"/><w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/><w:lang w:val=\"en-US\" w:eastAsia=\"en-US\" w:bidi=\"ar-SA\"/></w:rPr></w:rPrDefault>"),
        "<w:pPrDefault><w:pPr><w:spacing w:after=\"140\" w:line=\"288\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults>".into(),
        "<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style>".into(),
        "<w:style w:type=\"character\" w:default=\"1\" w:styleId=\"DefaultParagraphFont\"><w:name w:val=\"Default Paragraph Font\"/><w:uiPriority w:val=\"1\"/><w:semiHidden/><w:unhideWhenUsed/></w:style>".into(),
        format!("<w:style w:type=\"paragraph\" w:styleId=\"Title\"><w:name w:val=\"Title\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"12\" w:space=\"8\" w:color=\"{ACCENT2}\"/></w:pBdr><w:spacing w:before=\"0\" w:after=\"240\" w:line=\"240\" w:lineRule=\"auto\"/><w:contextualSpacing/></w:pPr><w:rPr><w:rFonts w:ascii=\"Calibri Light\" w:hAnsi=\"Calibri Light\" w:cs=\"Calibri Light\"/><w:color w:val=\"{ACCENT}\"/><w:kern w:val=\"28\"/><w:sz w:val=\"52\"/><w:szCs w:val=\"52\"/></w:rPr></w:style>"),
        format!("<w:style w:type=\"paragraph\" w:styleId=\"Subtitle\"><w:name w:val=\"Subtitle\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/><w:pPr><w:spacing w:before=\"0\" w:after=\"280\"/></w:pPr><w:rPr><w:color w:val=\"{MUTED}\"/><w:sz w:val=\"26\"/><w:szCs w:val=\"26\"/></w:rPr></w:style>"),
        heading(1, 32, ACCENT, 360, 120),
        heading(2, 26, ACCENT2, 280, 100),
        heading(3, 23, "404040", 220, 80),
        "<w:style w:type=\"paragraph\" w:styleId=\"ListParagraph\"><w:name w:val=\"List Paragraph\"/><w:basedOn w:val=\"Normal\"/><w:qFormat/><w:pPr><w:spacing w:after=\"60\"/><w:ind w:left=\"720\"/><w:contextualSpacing/></w:pPr></w:style>".into(),
        format!("<w:style w:type=\"paragraph\" w:styleId=\"Quote\"><w:name w:val=\"Quote\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/><w:pPr><w:pBdr><w:left w:val=\"single\" w:sz=\"18\" w:space=\"10\" w:color=\"{ACCENT3}\"/></w:pBdr><w:spacing w:before=\"120\" w:after=\"200\"/><w:ind w:left=\"360\" w:right=\"360\"/></w:pPr><w:rPr><w:i/><w:iCs/><w:color w:val=\"4B5563\"/></w:rPr></w:style>"),
        "<w:style w:type=\"paragraph\" w:styleId=\"Code\"><w:name w:val=\"Code\"/><w:basedOn w:val=\"Normal\"/><w:qFormat/><w:pPr><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F4F5F7\"/><w:spacing w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/><w:ind w:left=\"120\" w:right=\"120\"/></w:pPr><w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:cs=\"Consolas\"/><w:color w:val=\"24292F\"/><w:sz w:val=\"19\"/><w:szCs w:val=\"19\"/></w:rPr></w:style>".into(),
        format!("<w:style w:type=\"character\" w:styleId=\"Hyperlink\"><w:name w:val=\"Hyperlink\"/><w:basedOn w:val=\"DefaultParagraphFont\"/><w:uiPriority w:val=\"99\"/><w:unhideWhenUsed/><w:rPr><w:color w:val=\"{ACCENT2}\"/><w:u w:val=\"single\"/></w:rPr></w:style>"),
        "<w:style w:type=\"table\" w:default=\"1\" w:styleId=\"TableNormal\"><w:name w:val=\"Normal Table\"/><w:uiPriority w:val=\"99\"/><w:semiHidden/><w:unhideWhenUsed/><w:tblPr><w:tblInd w:w=\"0\" w:type=\"dxa\"/><w:tblCellMar><w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"108\" w:type=\"dxa\"/><w:bottom w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"108\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style>".into(),
        "<w:style w:type=\"table\" w:styleId=\"PixoTable\"><w:name w:val=\"Pixo Table\"/><w:basedOn w:val=\"TableNormal\"/><w:uiPriority w:val=\"59\"/>".into(),
        "<w:pPr><w:spacing w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr><w:rPr><w:sz w:val=\"20\"/><w:szCs w:val=\"20\"/></w:rPr>".into(),
        format!("<w:tblPr><w:tblStyleRowBandSize w:val=\"1\"/><w:tblBorders>{}{}{}{}{}<w:insideV w:val=\"nil\"/></w:tblBorders>", side("top"), side("left"), side("bottom"), side("right"), side("insideH")),
        "<w:tblCellMar><w:top w:w=\"70\" w:type=\"dxa\"/><w:left w:w=\"115\" w:type=\"dxa\"/><w:bottom w:w=\"70\" w:type=\"dxa\"/><w:right w:w=\"115\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr>".into(),
        format!("<w:tblStylePr w:type=\"firstRow\"><w:rPr><w:b/><w:bCs/><w:color w:val=\"FFFFFF\"/></w:rPr><w:tcPr><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{ACCENT}\"/></w:tcPr></w:tblStylePr>"),
        format!("<w:tblStylePr w:type=\"band1Horz\"><w:tcPr><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{BAND}\"/></w:tcPr></w:tblStylePr>"),
        "</w:style></w:styles>".into(),
    ]
    .concat()
}
