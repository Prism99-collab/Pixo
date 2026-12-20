//! PowerPoint decks, 16:9, in the house style (Pixo 2's DocPptx.cs). From markdown: the first "# " heading (and the
//! line under it) is the title slide (navy, white title); each "## " heading starts a slide; a later "# " heading is a
//! section slide; "---" also starts a new slide. A slide shows its bullets (nested, bold words kept; two columns when
//! there are many), its text, and a table if it has one (navy header, light bands). Lines starting "Notes:" are left
//! out of the slide (they are for the speaker). Text sizes follow how much there is, so nothing runs off the slide.
//! Every slide but the first carries its number.

use crate::md::*;
use crate::re::re;
use crate::text;

#[derive(Clone, Debug, Default)]
struct Item {
    text: String,
    level: usize,
    numbered: bool,
    num: i64,
}

#[derive(Clone, Debug, Default)]
struct SlideSpec {
    title: String,
    subtitle: Option<String>,
    notes: Vec<String>,
    cover: bool,
    section: bool,
    items: Vec<Item>,
    text: Vec<String>,
    table: Option<Vec<Vec<String>>>,
    align: Option<Vec<char>>,
}

impl SlideSpec {
    fn has_body(&self) -> bool {
        !self.items.is_empty() || !self.text.is_empty() || self.table.is_some()
    }
}

const SLIDE_W: i64 = 12192000; // 13.33 × 7.5 in
const SLIDE_H: i64 = 6858000;
const EMU: f64 = 12700.0; // points to EMU
const NS: &str = "xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"";
const GROUP_PROPS: &str = "<p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>";

fn slides_from(md: &str, fallback_title: &str) -> Vec<SlideSpec> {
    let mut slides: Vec<SlideSpec> = Vec::new();
    let mut cur: Option<usize> = None;
    fn new(slides: &mut Vec<SlideSpec>, cur: &mut Option<usize>, title: String) -> usize {
        slides.push(SlideSpec { title, ..SlideSpec::default() });
        *cur = Some(slides.len() - 1);
        slides.len() - 1
    }
    // the slide content goes on: the current one, or a new one when there's none or it's the cover
    fn host(slides: &mut Vec<SlideSpec>, cur: &mut Option<usize>) -> usize {
        match *cur {
            Some(i) if !slides[i].cover => i,
            _ => new(slides, cur, String::new()),
        }
    }
    let md = re!(r"(?i)\n(?=[ \t]*(?:speaker\s+)?notes?\s*:)").replace(md, "\n\n");
    for b in parse(&md) {
        match b.kind {
            Kind::Heading if b.level == 1 && slides.is_empty() => {
                let i = new(&mut slides, &mut cur, plain(&b.text));
                slides[i].cover = true;
            }
            Kind::Heading if b.level == 1 => {
                let i = new(&mut slides, &mut cur, plain(&b.text));
                slides[i].section = true;
            }
            Kind::Heading if b.level == 2 => {
                new(&mut slides, &mut cur, plain(&b.text));
            }
            Kind::Heading => {
                let i = cur.unwrap_or_else(|| new(&mut slides, &mut cur, String::new()));
                slides[i].items.push(Item { text: format!("**{}**", plain(&b.text)), ..Item::default() });
            }
            Kind::Rule | Kind::PageBreak => {
                if cur.is_some_and(|i| slides[i].has_body() || slides[i].cover || slides[i].section) {
                    cur = None;
                }
            }
            Kind::Paragraph if re!(r"(?i)^\s*(speaker\s+)?notes?\s*:").is_match(&b.text) => {
                let notes = re!(r"(?i)^\s*(?:speaker\s+)?notes?\s*:\s*").replace(&b.text, "");
                if !notes.is_empty() {
                    let i = cur.unwrap_or_else(|| new(&mut slides, &mut cur, String::new()));
                    slides[i].notes.push(notes);
                }
            }
            Kind::Paragraph => match cur {
                Some(i) if (slides[i].cover || slides[i].section) && slides[i].subtitle.is_none() && !slides[i].has_body() => slides[i].subtitle = Some(plain(&b.text)),
                _ => {
                    let i = host(&mut slides, &mut cur);
                    slides[i].text.push(b.text);
                }
            },
            Kind::Quote => {
                let i = host(&mut slides, &mut cur);
                slides[i].text.push(format!("“{}”", b.text));
            }
            Kind::Bullet | Kind::Number => {
                let i = host(&mut slides, &mut cur);
                slides[i].items.push(Item { text: b.text, level: b.level.min(2), numbered: b.kind == Kind::Number, num: b.num });
            }
            Kind::Code => {
                let i = host(&mut slides, &mut cur);
                slides[i].text.extend(b.text.split('\n').map(|line| format!("`{line}`")));
            }
            Kind::Table => {
                let mut i = host(&mut slides, &mut cur);
                if slides[i].table.is_some() {
                    let title = slides[i].title.clone();
                    i = new(&mut slides, &mut cur, title);
                }
                slides[i].table = Some(b.rows);
                slides[i].align = b.align;
            }
        }
    }
    for s in &mut slides {
        // a section heading with content under it is a normal slide
        if s.section && s.has_body() {
            s.section = false;
        }
        // "Thank you", "Questions?", "Contact": a closing slide, dark like the cover, its line under the title
        if !s.cover && s.table.is_none() && s.items.is_empty() && s.text.len() <= 2 && re!(r"(?i)^\s*(thanks?|thank you|merci|questions?|q\s*&\s*a|contact|get in touch|shukran|شكرا)(?!\w)").is_match(&s.title) {
            s.section = true;
            if !s.text.is_empty() {
                s.subtitle = Some(s.text.iter().map(|t| plain(t)).collect::<Vec<_>>().join("   "));
            }
            s.text.clear();
        }
    }
    if slides.is_empty() {
        slides.push(SlideSpec { title: readable(fallback_title), cover: true, ..SlideSpec::default() });
    }
    // Keep tables and long lists at readable sizes. Repeat the column
    // headings on each continuation instead of shrinking a whole dataset.
    slides.into_iter().flat_map(paginate).collect()
}

fn paginate(slide: SlideSpec) -> Vec<SlideSpec> {
    if slide.cover || slide.section {
        return vec![slide];
    }
    let mut out = Vec::new();
    let mut page = 1;
    let mut next = |out: &mut Vec<SlideSpec>, current: &mut SlideSpec| {
        page += 1;
        out.push(std::mem::replace(current, SlideSpec { title: format!("{} ({page})", slide.title), align: slide.align.clone(), ..SlideSpec::default() }));
    };
    let mut current = SlideSpec { title: slide.title.clone(), subtitle: slide.subtitle.clone(), align: slide.align.clone(), notes: slide.notes.clone(), ..SlideSpec::default() };
    let mut units = 0;
    let lines = |t: &str| ((plain(t).encode_utf16().count() + 61) / 62).max(1);
    for t in &slide.text {
        let cost = lines(t);
        if units > 0 && units + cost > 8 {
            next(&mut out, &mut current);
            units = 0;
        }
        current.text.push(t.clone());
        units += cost;
    }
    for item in &slide.items {
        let cost = lines(&item.text);
        if units > 0 && units + cost > 8 {
            next(&mut out, &mut current);
            units = 0;
        }
        current.items.push(item.clone());
        units += cost;
    }
    if let Some(rows) = slide.table.as_ref().filter(|r| !r.is_empty()) {
        if units > 3 || units > 0 && rows.len() > 7 {
            next(&mut out, &mut current);
        }
        let mut table = vec![rows[0].clone()];
        for row in &rows[1..] {
            if table.len() == 10 {
                current.table = Some(std::mem::replace(&mut table, vec![rows[0].clone()]));
                next(&mut out, &mut current);
            }
            table.push(row.clone());
        }
        current.table = Some(table);
    }
    out.push(current);
    out
}

pub(crate) fn pptx(md: &str, fallback_title: &str) -> Result<Vec<u8>, String> {
    let slides = slides_from(md, fallback_title);
    let mut parts = Parts::default();
    let mut ids = String::new();
    let rel = |id: &str, kind: &str, target: &str| format!("<Relationship Id=\"{id}\" Type=\"{REL_NS}/{kind}\" Target=\"{target}\"/>");
    let mut rels = rel("rId1", "slideMaster", "slideMasters/slideMaster1.xml") + &rel("rId2", "theme", "theme/theme1.xml") + &rel("rId3", "presProps", "presProps.xml") + &rel("rId4", "viewProps", "viewProps.xml") + &rel("rId5", "tableStyles", "tableStyles.xml");
    let kind = |part: &str, kind: &str| format!("<Override PartName=\"/ppt/{part}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.{kind}+xml\"/>");
    let mut types = String::new();
    let has_notes = slides.iter().any(|s| !s.notes.is_empty());
    if has_notes {
        rels += &rel("rId6", "notesMaster", "notesMasters/notesMaster1.xml");
        types += &kind("notesMasters/notesMaster1", "presentationml.notesMaster");
    }
    for (i, slide) in slides.iter().enumerate() {
        let n = i + 1;
        parts.set(format!("ppt/slides/slide{n}.xml"), slide_xml(slide, n));
        let mut slide_rels = rel("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml");
        if !slide.notes.is_empty() {
            slide_rels += &rel("rId2", "notesSlide", &format!("../notesSlides/notesSlide{n}.xml"));
        }
        parts.set(format!("ppt/slides/_rels/slide{n}.xml.rels"), format!("{XML_HEAD}{RELS_OPEN}{slide_rels}</Relationships>"));
        if !slide.notes.is_empty() {
            types += &kind(&format!("notesSlides/notesSlide{n}"), "presentationml.notesSlide");
            parts.set(format!("ppt/notesSlides/notesSlide{n}.xml"), notes_page(Some(&slide.notes)));
            parts.set(format!("ppt/notesSlides/_rels/notesSlide{n}.xml.rels"), format!("{XML_HEAD}{RELS_OPEN}{}{}</Relationships>", rel("rId1", "notesMaster", "../notesMasters/notesMaster1.xml"), rel("rId2", "slide", &format!("../slides/slide{n}.xml"))));
        }
        ids += &format!("<p:sldId id=\"{}\" r:id=\"rId{}\"/>", 256 + i, 10 + i);
        rels += &rel(&format!("rId{}", 10 + i), "slide", &format!("slides/slide{n}.xml"));
        types += &kind(&format!("slides/slide{n}"), "presentationml.slide");
    }
    parts.set(
        "[Content_Types].xml",
        format!(
            "{XML_HEAD}{TYPES_HEAD}{}{}{}{}{}{}{}{types}{CORE_TYPE}</Types>",
            kind("presentation", "presentationml.presentation.main"),
            kind("slideMasters/slideMaster1", "presentationml.slideMaster"),
            kind("slideLayouts/slideLayout1", "presentationml.slideLayout"),
            kind("theme/theme1", "theme"),
            kind("presProps", "presentationml.presProps"),
            kind("viewProps", "presentationml.viewProps"),
            kind("tableStyles", "presentationml.tableStyles")
        ),
    );
    parts.set("_rels/.rels", format!("{XML_HEAD}{RELS_OPEN}{}{CORE_REL}</Relationships>", rel("rId1", "officeDocument", "ppt/presentation.xml")));
    parts.set("docProps/core.xml", core_props(if slides[0].title.is_empty() { fallback_title } else { &slides[0].title }));
    parts.set(
        "ppt/presentation.xml",
        format!(
            "{XML_HEAD}<p:presentation {NS} saveSubsetFonts=\"1\"><p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>{}<p:sldIdLst>{ids}</p:sldIdLst><p:sldSz cx=\"{SLIDE_W}\" cy=\"{SLIDE_H}\"/><p:notesSz cx=\"6858000\" cy=\"9144000\"/><p:defaultTextStyle><a:lvl1pPr><a:defRPr lang=\"en-US\"/></a:lvl1pPr></p:defaultTextStyle></p:presentation>",
            if has_notes { "<p:notesMasterIdLst><p:notesMasterId r:id=\"rId6\"/></p:notesMasterIdLst>" } else { "" }
        ),
    );
    if has_notes {
        parts.set("ppt/notesMasters/notesMaster1.xml", notes_page(None));
        parts.set("ppt/notesMasters/_rels/notesMaster1.xml.rels", format!("{XML_HEAD}{RELS_OPEN}{}</Relationships>", rel("rId1", "theme", "../theme/theme1.xml")));
    }
    parts.set("ppt/_rels/presentation.xml.rels", format!("{XML_HEAD}{RELS_OPEN}{rels}</Relationships>"));
    parts.set("ppt/presProps.xml", format!("{XML_HEAD}<p:presentationPr {NS}/>"));
    parts.set("ppt/viewProps.xml", format!("{XML_HEAD}<p:viewPr {NS}><p:normalViewPr><p:restoredLeft sz=\"15620\"/><p:restoredTop sz=\"94660\"/></p:normalViewPr><p:gridSpacing cx=\"76200\" cy=\"76200\"/></p:viewPr>"));
    parts.set("ppt/tableStyles.xml", format!("{XML_HEAD}<a:tblStyleLst xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" def=\"{{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}}\"/>"));
    const COLOR_MAP: &str = "<p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>";
    parts.set(
        "ppt/slideMasters/slideMaster1.xml",
        format!(
            "{XML_HEAD}<p:sldMaster {NS}><p:cSld><p:bg><p:bgRef idx=\"1001\"><a:schemeClr val=\"bg1\"/></p:bgRef></p:bg><p:spTree>{GROUP_PROPS}</p:spTree></p:cSld>{COLOR_MAP}<p:sldLayoutIdLst><p:sldLayoutId id=\"2147483649\" r:id=\"rId1\"/></p:sldLayoutIdLst>\
<p:txStyles><p:titleStyle><a:lvl1pPr><a:defRPr sz=\"3200\"><a:latin typeface=\"+mj-lt\"/></a:defRPr></a:lvl1pPr></p:titleStyle><p:bodyStyle><a:lvl1pPr><a:defRPr sz=\"2000\"><a:latin typeface=\"+mn-lt\"/></a:defRPr></a:lvl1pPr></p:bodyStyle><p:otherStyle><a:lvl1pPr><a:defRPr sz=\"1800\"><a:latin typeface=\"+mn-lt\"/></a:defRPr></a:lvl1pPr></p:otherStyle></p:txStyles></p:sldMaster>"
        ),
    );
    parts.set("ppt/slideMasters/_rels/slideMaster1.xml.rels", format!("{XML_HEAD}{RELS_OPEN}{}{}</Relationships>", rel("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"), rel("rId2", "theme", "../theme/theme1.xml")));
    parts.set("ppt/slideLayouts/slideLayout1.xml", format!("{XML_HEAD}<p:sldLayout {NS} type=\"blank\" preserve=\"1\"><p:cSld name=\"Blank\"><p:spTree>{GROUP_PROPS}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"));
    parts.set("ppt/slideLayouts/_rels/slideLayout1.xml.rels", format!("{XML_HEAD}{RELS_OPEN}{}</Relationships>", rel("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")));
    parts.set("ppt/theme/theme1.xml", theme());
    parts.zip()
}

// ───────────── one slide ─────────────

fn notes_page(notes: Option<&Vec<String>>) -> String {
    let kind = if notes.is_some() { "notes" } else { "notesMaster" };
    let text = match notes {
        Some(notes) => notes.iter().map(|n| para(n, 1200, INK, false, None, 100)).collect::<String>(),
        None => "<a:p/>".into(),
    };
    let color_map = match notes {
        None => "<p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>",
        Some(_) => "<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>",
    };
    format!(
        "{XML_HEAD}<p:{kind} xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\">\n  <p:cSld><p:spTree>{GROUP_PROPS}\n    <p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Slide\"/><p:cNvSpPr/><p:nvPr><p:ph type=\"sldImg\"/></p:nvPr></p:nvSpPr>\n      <p:spPr><a:xfrm><a:off x=\"457200\" y=\"457200\"/><a:ext cx=\"5943600\" cy=\"3343275\"/></a:xfrm></p:spPr></p:sp>\n    <p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Speaker notes\"/><p:cNvSpPr/><p:nvPr><p:ph type=\"body\" idx=\"1\"/></p:nvPr></p:nvSpPr>\n      <p:spPr><a:xfrm><a:off x=\"457200\" y=\"4114800\"/><a:ext cx=\"5943600\" cy=\"4572000\"/></a:xfrm></p:spPr>\n      <p:txBody><a:bodyPr/><a:lstStyle/>{text}</p:txBody></p:sp>\n  </p:spTree></p:cSld>{color_map}\n</p:{kind}>"
    )
}

fn inches(v: f64) -> i64 {
    (v * 914400.0) as i64
}

/// The shapes of a slide as they're added (each takes the next id).
struct Shapes {
    sp: String,
    id: u32,
}

impl Shapes {
    fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, color: &str) {
        let id = self.id;
        self.id += 1;
        self.sp += &format!(
            "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Shape {}\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val=\"{color}\"/></a:solidFill><a:ln><a:noFill/></a:ln></p:spPr></p:sp>",
            self.id,
            inches(x),
            inches(y),
            inches(w),
            inches(h)
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn text_box(&mut self, x: f64, y: f64, w: f64, h: f64, paras: &str, anchor: &str, name: &str) {
        let id = self.id;
        self.id += 1;
        self.sp += &format!(
            "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name} {}\"/><p:cNvSpPr txBox=\"1\"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/></p:spPr>\
<p:txBody><a:bodyPr wrap=\"square\" lIns=\"0\" tIns=\"0\" rIns=\"0\" bIns=\"0\" anchor=\"{anchor}\"><a:normAutofit/></a:bodyPr><a:lstStyle/>{paras}</p:txBody></p:sp>",
            self.id,
            inches(x),
            inches(y),
            inches(w),
            inches(h)
        );
    }
}

fn slide_xml(s: &SlideSpec, number: usize) -> String {
    let mut sh = Shapes { sp: String::new(), id: 2 };
    let dark = s.cover || s.section;
    let title_len = s.title.encode_utf16().count();
    let mj = Some("+mj-lt");

    if s.cover {
        sh.rect(0.9, 2.55, 1.1, 0.07, ACCENT3);
        sh.text_box(0.9, 2.8, 11.4, 1.9, &para(&s.title, if title_len > 60 { 3600 } else { 4400 }, "FFFFFF", true, mj, 95), "b", "Title");
        if let Some(sub) = &s.subtitle {
            sh.text_box(0.9, 4.85, 11.0, 1.2, &para(sub, 2000, "C9D3E6", false, None, 100), "t", "Subtitle");
        }
    } else if s.section {
        sh.text_box(0.9, 2.6, 11.4, 1.6, &para(&s.title, 4000, "FFFFFF", true, mj, 100), "b", "Title");
        sh.rect(0.9, 4.4, 0.9, 0.06, ACCENT3);
        if let Some(sub) = &s.subtitle {
            sh.text_box(0.9, 4.65, 11.0, 1.0, &para(sub, 1800, "C9D3E6", false, None, 100), "t", "Subtitle");
        }
    } else {
        // the title, with a short accent bar beside it
        let title_top = 0.55;
        if !s.title.is_empty() {
            sh.rect(0.62, title_top + 0.08, 0.07, 0.5, ACCENT2);
            sh.text_box(0.9, title_top, 11.6, 0.72, &para(&s.title, if title_len > 55 { 2400 } else { 2800 }, INK, true, mj, 100), "ctr", "Title");
        }
        let (top, bottom, left, width) = (if s.title.is_empty() { 0.7 } else { 1.62 }, 6.75, 0.9, 11.6);
        let count = s.items.len() + s.text.len();
        let text_h = match &s.table {
            Some(_) if count > 0 => (0.45 * count as f64 + 0.2).min(1.9),
            Some(_) => 0.0,
            None => bottom - top,
        };
        if count > 0 {
            let texts: Vec<(usize, usize)> = s.items.iter().map(|i| (plain(&i.text).encode_utf16().count(), i.level)).chain(s.text.iter().map(|t| (plain(t).encode_utf16().count(), 0))).collect();
            // how tall the text would be at a size, in one column of a width (inches): wrapped lines plus the gaps
            let tall = |width_in: f64, sz: i64| {
                let pt = sz as f64 / 100.0;
                let h: f64 = texts
                    .iter()
                    .map(|&(len, lvl)| {
                        let per_line = ((width_in - 0.4 - lvl as f64 * 0.44) * 72.0 / (pt * 0.52)).max(8.0);
                        (len.max(1) as f64 / per_line).ceil() * pt * 1.25 + pt * 0.42
                    })
                    .sum();
                h / 72.0
            };
            // big and calm when there's little to say: the largest size that fits (fewer points may go larger)
            let sizes: &[i64] = if s.table.is_some() {
                &[1800, 1600, 1400]
            } else if count <= 3 {
                &[2800, 2400, 2000, 1800, 1600]
            } else if count <= 5 {
                &[2400, 2000, 1800, 1600]
            } else {
                &[2000, 1800, 1600]
            };
            let fits = sizes.iter().copied().find(|&z| tall(width, z) <= text_h);
            // nothing fits in one column: two columns (points only), at the largest size that fits half
            let two_cols = fits.is_none() && s.table.is_none() && s.text.is_empty() && s.items.len() >= 4;
            if two_cols {
                let size = [1800, 1600, 1400].into_iter().find(|&z| tall(width / 2.0 - 0.25, z) / 2.0 <= text_h).unwrap_or(1400);
                let mut half = s.items.len().div_ceil(2);
                // keep a sub-point with its parent
                while half < s.items.len() && s.items[half].level > 0 {
                    half += 1;
                }
                sh.text_box(left, top, width / 2.0 - 0.25, text_h, &body_paras(&s.items[..half], &[], size), "t", "Content");
                sh.text_box(left + width / 2.0 + 0.25, top, width / 2.0 - 0.25, text_h, &body_paras(&s.items[half..], &[], size), "t", "Content");
            } else {
                sh.text_box(left, top, width, text_h, &body_paras(&s.items, &s.text, fits.unwrap_or(sizes[sizes.len() - 1])), "t", "Content");
            }
        }
        if let Some(table) = &s.table {
            let id = sh.id;
            sh.id += 1;
            sh.sp += &table_frame(table, s.align.as_deref(), inches(left), inches(top + text_h + if text_h > 0.0 { 0.25 } else { 0.0 }), inches(width), inches(bottom - top - text_h - 0.3), id);
        }
        // the slide's number
        sh.text_box(
            12.0,
            7.0,
            0.8,
            0.3,
            &format!("<a:p><a:pPr algn=\"r\"/><a:fld id=\"{{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}}\" type=\"slidenum\"><a:rPr lang=\"en-US\" sz=\"1000\"><a:solidFill><a:srgbClr val=\"9AA1AC\"/></a:solidFill></a:rPr><a:t>{number}</a:t></a:fld></a:p>"),
            "t",
            "Slide Number",
        );
    }

    let bg = if dark {
        format!("<p:bg><p:bgPr><a:gradFill rotWithShape=\"1\"><a:gsLst><a:gs pos=\"0\"><a:srgbClr val=\"{ACCENT}\"/></a:gs><a:gs pos=\"100000\"><a:srgbClr val=\"14213D\"/></a:gs></a:gsLst><a:lin ang=\"2700000\" scaled=\"0\"/></a:gradFill><a:effectLst/></p:bgPr></p:bg>")
    } else {
        "<p:bg><p:bgPr><a:solidFill><a:srgbClr val=\"FFFFFF\"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>".to_string()
    };
    format!("{XML_HEAD}<p:sld {NS}><p:cSld>{bg}<p:spTree>{GROUP_PROPS}{}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>", sh.sp)
}

/// Runs of text as DrawingML: bold, italic and code kept, links clickable-looking (blue).
fn runs_dml(text: &str, size: i64, color: &str, bold: bool, font: Option<&str>) -> String {
    let mut sb = String::new();
    for r in runs(text) {
        let c = if r.link.is_some() { ACCENT2 } else { color };
        let f = if r.code { "<a:latin typeface=\"Consolas\"/>".to_string() } else { font.map(|f| format!("<a:latin typeface=\"{f}\"/>")).unwrap_or_default() };
        sb += &format!(
            "<a:r><a:rPr lang=\"en-US\" sz=\"{size}\"{}{}{} dirty=\"0\"><a:solidFill><a:srgbClr val=\"{c}\"/></a:solidFill>{f}</a:rPr><a:t>{}</a:t></a:r>",
            if r.bold || bold { " b=\"1\"" } else { "" },
            if r.italic { " i=\"1\"" } else { "" },
            if r.link.is_some() { " u=\"sng\"" } else { "" },
            x(&r.text)
        );
    }
    sb
}

fn para(text: &str, size: i64, color: &str, bold: bool, font: Option<&str>, line_spacing: i64) -> String {
    format!("<a:p><a:pPr><a:lnSpc><a:spcPct val=\"{}\"/></a:lnSpc></a:pPr>{}</a:p>", line_spacing * 1000, runs_dml(text, size, color, bold, font))
}

fn body_paras(items: &[Item], texts: &[String], size: i64) -> String {
    let mut sb = String::new();
    for t in texts {
        sb += &format!("<a:p><a:pPr><a:lnSpc><a:spcPct val=\"112000\"/></a:lnSpc><a:spcAft><a:spcPts val=\"{}\"/></a:spcAft><a:buNone/></a:pPr>{}</a:p>", size / 2, runs_dml(t, size, "374151", false, None));
    }
    for it in items {
        let level = it.level as i64;
        let sz = (size - level * 200).max(1200);
        let mar_l = 342900 + level * 400000;
        let bullet = if it.numbered && level == 0 {
            format!("<a:buClr><a:srgbClr val=\"{ACCENT2}\"/></a:buClr><a:buFont typeface=\"+mj-lt\"/><a:buAutoNum type=\"arabicPeriod\"{}/>", if it.num > 1 { format!(" startAt=\"{}\"", it.num) } else { String::new() })
        } else {
            format!("<a:buClr><a:srgbClr val=\"{}\"/></a:buClr><a:buFont typeface=\"Arial\"/><a:buChar char=\"{}\"/>", if level == 0 { ACCENT2 } else { ACCENT3 }, if level == 0 { "•" } else { "–" })
        };
        let is_header = re!(r"^\*\*[^*]+\*\*$").is_match(&it.text) && level == 0 && !it.numbered;
        if is_header {
            sb += &format!("<a:p><a:pPr><a:spcBef><a:spcPts val=\"{}\"/></a:spcBef><a:spcAft><a:spcPts val=\"200\"/></a:spcAft><a:buNone/></a:pPr>{}</a:p>", size / 2, runs_dml(&it.text, size, ACCENT, false, None));
        } else {
            sb += &format!(
                "<a:p><a:pPr marL=\"{mar_l}\" lvl=\"{level}\" indent=\"-285750\"><a:lnSpc><a:spcPct val=\"108000\"/></a:lnSpc><a:spcBef><a:spcPts val=\"{}\"/></a:spcBef>{bullet}</a:pPr>{}</a:p>",
                if level == 0 { size * 2 / 5 } else { 300 },
                runs_dml(&it.text, sz, if level == 0 { INK } else { "4B5563" }, false, None)
            );
        }
    }
    if sb.is_empty() {
        sb += "<a:p><a:endParaRPr lang=\"en-US\"/></a:p>";
    }
    sb
}

fn table_frame(rows: &[Vec<String>], align: Option<&[char]>, x_at: i64, y_at: i64, w: i64, max_h: i64, id: u32) -> String {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let size: i64 = if rows.len() > 10 || cols > 6 { 1200 } else if rows.len() > 7 || cols > 4 { 1400 } else { 1600 };
    let cell_plain = |r: &Vec<String>, c: usize| r.get(c).map(|t| plain(t)).unwrap_or_default();
    let want: Vec<f64> = (0..cols).map(|c| rows.iter().map(|r| text::len(&cell_plain(r, c))).max().unwrap_or(0).clamp(4, 40) as f64 + 3.0).collect();
    let sum: f64 = want.iter().sum();
    // as wide as the content needs (at least 60% of the slide's width, at most all of it): no lonely gaps
    let natural: f64 = want.iter().map(|v| v * size as f64 / 100.0 * 0.56 * EMU + 0.32 * 914400.0).sum();
    let tw = natural.clamp(w as f64 * 0.6, w as f64) as i64;
    let grid: Vec<i64> = want.iter().map(|v| (tw as f64 * v / sum) as i64).collect();
    let row_h = (max_h / rows.len().max(1) as i64).min((size as f64 / 100.0 * EMU * 2.5) as i64);
    let numeric: Vec<bool> = (0..cols)
        .map(|c| {
            let vals: Vec<String> = rows.iter().skip(1).map(|r| cell_plain(r, c).trim().to_string()).filter(|v| !v.is_empty()).collect();
            !vals.is_empty() && vals.iter().all(|v| looks_numeric(v))
        })
        .collect();
    let ln = |side: &str, color: &str| format!("<a:{side} w=\"6350\"><a:solidFill><a:srgbClr val=\"{color}\"/></a:solidFill></a:{side}>");
    let mut sb = format!("<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"{id}\" name=\"Table {id}\"/><p:cNvGraphicFramePr><a:graphicFrameLocks noGrp=\"1\"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr>");
    sb += &format!("<p:xfrm><a:off x=\"{x_at}\" y=\"{y_at}\"/><a:ext cx=\"{}\" cy=\"{}\"/></p:xfrm>", grid.iter().sum::<i64>(), row_h * rows.len() as i64);
    sb += "<a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr firstRow=\"1\" bandRow=\"1\"/><a:tblGrid>";
    for g in &grid {
        sb += &format!("<a:gridCol w=\"{g}\"/>");
    }
    sb += "</a:tblGrid>";
    for (r, row) in rows.iter().enumerate() {
        let head = r == 0;
        let total = r > 0 && is_total_row(row);
        let fill = if head { ACCENT } else if total { "E3E9F3" } else if r % 2 == 0 { BAND } else { "FFFFFF" };
        sb += &format!("<a:tr h=\"{row_h}\">");
        for c in 0..cols {
            let cell = row.get(c).map_or("", String::as_str);
            let a = match align.and_then(|a| a.get(c)) {
                Some(&a) if a != 'l' => a,
                _ if numeric[c] => 'r',
                _ => 'l',
            };
            let algn = match a {
                'r' => " algn=\"r\"",
                'c' => " algn=\"ctr\"",
                _ => "",
            };
            let runs = if plain(cell).is_empty() { format!("<a:endParaRPr lang=\"en-US\" sz=\"{size}\"/>") } else { runs_dml(cell, size, if head { "FFFFFF" } else { INK }, head || total, None) };
            let edge = if head { ACCENT } else { "FFFFFF" };
            sb += &format!(
                "<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr{algn}/>{runs}</a:p></a:txBody><a:tcPr marL=\"91440\" marR=\"91440\" marT=\"45720\" marB=\"45720\" anchor=\"ctr\">{}{}{}{}<a:solidFill><a:srgbClr val=\"{fill}\"/></a:solidFill></a:tcPr></a:tc>",
                ln("lnL", edge),
                ln("lnR", edge),
                ln("lnT", if total { ACCENT2 } else { RULE }),
                ln("lnB", RULE)
            );
        }
        sb += "</a:tr>";
    }
    sb + "</a:tbl></a:graphicData></a:graphic></p:graphicFrame>"
}

fn theme() -> String {
    let three = |x: &str| x.repeat(3);
    let fill = "<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>";
    format!(
        "{XML_HEAD}<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" name=\"Pixo\"><a:themeElements>\
<a:clrScheme name=\"Pixo\"><a:dk1><a:srgbClr val=\"{INK}\"/></a:dk1><a:lt1><a:srgbClr val=\"FFFFFF\"/></a:lt1><a:dk2><a:srgbClr val=\"{ACCENT}\"/></a:dk2><a:lt2><a:srgbClr val=\"EEF2F8\"/></a:lt2>\
<a:accent1><a:srgbClr val=\"{ACCENT2}\"/></a:accent1><a:accent2><a:srgbClr val=\"ED7D31\"/></a:accent2><a:accent3><a:srgbClr val=\"70AD47\"/></a:accent3><a:accent4><a:srgbClr val=\"FFC000\"/></a:accent4><a:accent5><a:srgbClr val=\"{ACCENT3}\"/></a:accent5><a:accent6><a:srgbClr val=\"7030A0\"/></a:accent6>\
<a:hlink><a:srgbClr val=\"{ACCENT2}\"/></a:hlink><a:folHlink><a:srgbClr val=\"7030A0\"/></a:folHlink></a:clrScheme>\
<a:fontScheme name=\"Pixo\"><a:majorFont><a:latin typeface=\"Segoe UI Semibold\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:majorFont><a:minorFont><a:latin typeface=\"Segoe UI\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:minorFont></a:fontScheme>\
<a:fmtScheme name=\"Pixo\"><a:fillStyleLst>{}</a:fillStyleLst>\
<a:lnStyleLst><a:ln w=\"6350\">{fill}</a:ln><a:ln w=\"12700\">{fill}</a:ln><a:ln w=\"19050\">{fill}</a:ln></a:lnStyleLst>\
<a:effectStyleLst>{}</a:effectStyleLst>\
<a:bgFillStyleLst>{}</a:bgFillStyleLst></a:fmtScheme>\
</a:themeElements><a:objectDefaults/><a:extraClrSchemeLst/></a:theme>",
        three(fill),
        three("<a:effectStyle><a:effectLst/></a:effectStyle>"),
        three(fill)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_slides() {
        let md = "# Deck\nBy me\n## One\n- a\n  - b\n1. c\nNotes: say hi\n\ntext\n---\n> quote\n# Part two\n## Table\n| A | B |\n|--|--|\n| 1 | 2 |\n| x | y |\n\n| C |\n|--|\n| 3 |\n## Thank you!\nsee you";
        let s = slides_from(md, "f");
        let look: Vec<(&str, bool, bool, usize, usize, bool)> = s.iter().map(|s| (s.title.as_str(), s.cover, s.section, s.items.len(), s.text.len(), s.table.is_some())).collect();
        assert_eq!(
            look,
            vec![("Deck", true, false, 0, 0, false), ("One", false, false, 3, 1, false), ("", false, false, 0, 1, false), ("Part two", false, true, 0, 0, false), ("Table", false, false, 0, 0, true), ("Table", false, false, 0, 0, true), ("Thank you!", false, true, 0, 0, false)]
        );
        assert_eq!((s[0].subtitle.as_deref(), &s[1].notes, s[6].subtitle.as_deref()), (Some("By me"), &vec!["say hi".to_string()], Some("see you")));
        assert_eq!(slides_from("", "my_deck")[0].title, "my deck");
    }

    #[test]
    fn long_slides_go_on() {
        let bullets: String = (1..=20).map(|i| format!("- point {i}\n")).collect();
        let s = slides_from(&format!("## Many\n{bullets}"), "f");
        assert_eq!(s.iter().map(|s| (s.title.as_str(), s.items.len())).collect::<Vec<_>>(), [("Many", 8), ("Many (2)", 8), ("Many (3)", 4)]);
        let rows: String = (1..=20).map(|i| format!("| r{i} | {i} |\n")).collect();
        let s = slides_from(&format!("## Data\n| H | N |\n|--|--|\n{rows}"), "f");
        assert_eq!(s.iter().map(|s| s.table.as_ref().map_or(0, Vec::len)).collect::<Vec<_>>(), [10, 10, 3]);
        assert!(s.iter().all(|s| s.table.as_ref().unwrap()[0] == ["H", "N"]));
    }
}
