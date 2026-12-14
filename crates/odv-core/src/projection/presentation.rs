use super::plain_inlines;
use super::presenter_notes::render_presenter_notes_panel_html;
use crate::ast::{BlockNode, BreakTarget, DocumentAst, NodeId, ViewMode, Visibility, escape_html};
pub use crate::ast::{ListReveal, PresentationConfig, SlideTransition};
use crate::i18n::tr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenRatio {
    Desktop16x9,
    MobilePortrait,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlideSubItem {
    pub id: NodeId,
    pub level: u8,
    pub text: String,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlideList {
    pub id: NodeId,
    pub ordered: bool,
    pub items: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlideBlock {
    Paragraph {
        id: NodeId,
        text: String,
    },
    Blockquote {
        id: NodeId,
        text: String,
    },
    Aside {
        id: NodeId,
        title: String,
        body: String,
    },
    CalcTable {
        id: NodeId,
        title: String,
        html: String,
        plain_summary: String,
    },
    SemanticTable {
        id: NodeId,
        title: String,
        html: String,
        plain_summary: String,
    },
    StructuredList {
        id: NodeId,
        title: String,
        table_html: String,
        cards_html: String,
        plain_summary: String,
    },
    Media {
        id: NodeId,
        media_id: String,
        alt: String,
        paper_url: Option<String>,
    },
}

impl SlideBlock {
    pub fn id(&self) -> NodeId {
        match self {
            Self::Paragraph { id, .. }
            | Self::Blockquote { id, .. }
            | Self::Aside { id, .. }
            | Self::CalcTable { id, .. }
            | Self::SemanticTable { id, .. }
            | Self::StructuredList { id, .. }
            | Self::Media { id, .. } => *id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slide {
    pub index: usize,
    pub heading_id: Option<NodeId>,
    pub title: String,
    pub level: u8,
    pub keypoints: Vec<String>,
    pub sub_items: Vec<SlideSubItem>,
    pub lists: Vec<SlideList>,
    pub slide_blocks: Vec<SlideBlock>,
    pub speaker_cues: Vec<String>,
    pub script_notes: Vec<String>,
    pub presenter_notes: Vec<String>,
}

impl Slide {
    fn empty(index: usize, title: String, level: u8) -> Self {
        Self {
            index,
            heading_id: None,
            title,
            level,
            keypoints: Vec::new(),
            sub_items: Vec::new(),
            lists: Vec::new(),
            slide_blocks: Vec::new(),
            speaker_cues: Vec::new(),
            script_notes: Vec::new(),
            presenter_notes: Vec::new(),
        }
    }

    fn is_blank(&self) -> bool {
        self.title.is_empty() && self.lists.is_empty() && self.slide_blocks.is_empty()
    }

    fn push_speaker_cue(&mut self, cue: &str) {
        self.speaker_cues.push(cue.to_string());
        self.presenter_notes.push(cue.to_string());
    }

    fn push_script_note(&mut self, note: String) {
        self.script_notes.push(note.clone());
        self.presenter_notes.push(note);
    }

    pub fn first_block_id(&self) -> Option<NodeId> {
        self.heading_id
            .or_else(|| self.sub_items.first().map(|s| s.id))
            .or_else(|| self.lists.first().map(|l| l.id))
            .or_else(|| self.slide_blocks.first().map(SlideBlock::id))
    }

    pub fn contains_block(&self, id: NodeId) -> bool {
        self.heading_id == Some(id)
            || self.sub_items.iter().any(|s| s.id == id)
            || self.lists.iter().any(|l| l.id == id)
            || self.slide_blocks.iter().any(|b| b.id() == id)
    }
}

/// Split a single-source `DocumentAst` into presentation screens (`Slide`),
/// keeping headings, annotations, lists, blockquotes and `OnlySlide` blocks on the main screen,
/// while routing dedicated cues and prose paragraphs exclusively to presenter notes.
pub fn build_slides(doc: &DocumentAst) -> Vec<Slide> {
    let calc_ctx = crate::model::calc::CalcDocumentContext::from_doc(doc);
    let mut slides: Vec<Slide> = Vec::new();

    for block in &doc.blocks {
        let vis = block.visibility();
        if !crate::projection::is_visibility_allowed_in_mode(vis, ViewMode::Presentation) {
            continue;
        }

        match block {
            BlockNode::PageBreak {
                target: BreakTarget::Screen,
                ..
            } => {
                if slides.last().is_some_and(|s| !s.is_blank()) {
                    slides.push(Slide::empty(slides.len(), String::new(), 2));
                }
            }
            BlockNode::Heading {
                id,
                level,
                children,
                note,
                ..
            } if *level <= 2 => {
                let title = calc_ctx.resolve_inline_text(&plain_inlines(children));
                let resolved_note = note.as_deref().map(|n| calc_ctx.resolve_inline_text(n));
                let should_reuse = slides.last().is_some_and(Slide::is_blank);
                if should_reuse {
                    if let Some(last) = slides.last_mut() {
                        last.heading_id = Some(*id);
                        last.title = title;
                        last.level = *level;
                        if let Some(n) = resolved_note {
                            last.keypoints.push(n);
                        }
                        if let Some(pnote) = doc.presenter_note(*id) {
                            last.push_speaker_cue(&calc_ctx.resolve_inline_text(pnote));
                        }
                    }
                } else {
                    let mut slide = Slide::empty(slides.len(), title, *level);
                    slide.heading_id = Some(*id);
                    if let Some(n) = resolved_note {
                        slide.keypoints.push(n);
                    }
                    if let Some(pnote) = doc.presenter_note(*id) {
                        slide.push_speaker_cue(&calc_ctx.resolve_inline_text(pnote));
                    }
                    slides.push(slide);
                }
            }
            BlockNode::Heading {
                id,
                level,
                children,
                note,
                ..
            } => {
                ensure_slide(&mut slides, &doc.title);
                if let Some(last) = slides.last_mut() {
                    last.sub_items.push(SlideSubItem {
                        id: *id,
                        level: *level,
                        text: calc_ctx.resolve_inline_text(&plain_inlines(children)),
                        note: note.as_deref().map(|n| calc_ctx.resolve_inline_text(n)),
                    });
                    if let Some(pnote) = doc.presenter_note(*id) {
                        last.push_speaker_cue(&calc_ctx.resolve_inline_text(pnote));
                    }
                }
            }
            BlockNode::List {
                id, ordered, items, ..
            } => {
                ensure_slide(&mut slides, &doc.title);
                if let Some(last) = slides.last_mut() {
                    let item_texts: Vec<String> = items
                        .iter()
                        .map(|it| calc_ctx.resolve_inline_text(&plain_inlines(it)))
                        .filter(|s| !s.trim().is_empty())
                        .collect();
                    if !item_texts.is_empty() {
                        last.push_script_note(item_texts.join(" • "));
                        last.lists.push(SlideList {
                            id: *id,
                            ordered: *ordered,
                            items: item_texts,
                        });
                    }
                    if let Some(pnote) = doc.presenter_note(*id) {
                        last.push_speaker_cue(&calc_ctx.resolve_inline_text(pnote));
                    }
                }
            }
            BlockNode::Blockquote { id, children, .. } => {
                ensure_slide(&mut slides, &doc.title);
                if let Some(last) = slides.last_mut() {
                    let quote = calc_ctx.resolve_inline_text(&plain_inlines(children));
                    if !quote.trim().is_empty() {
                        last.push_script_note(quote.clone());
                        last.slide_blocks.push(SlideBlock::Blockquote {
                            id: *id,
                            text: quote,
                        });
                    }
                    if let Some(pnote) = doc.presenter_note(*id) {
                        last.push_speaker_cue(&calc_ctx.resolve_inline_text(pnote));
                    }
                }
            }
            BlockNode::Calc { id, model, .. } => {
                ensure_slide(&mut slides, &doc.title);
                if let Some(last) = slides.last_mut() {
                    let table = crate::model::calc::project_table(model, &model.default_view);
                    let html = crate::model::calc::render_calc_table_html(&table, true, false);
                    let plain_summary = crate::model::calc::render_calc_table_plain_summary(&table);
                    if !plain_summary.trim().is_empty() {
                        last.push_script_note(plain_summary.clone());
                    }
                    last.slide_blocks.push(SlideBlock::CalcTable {
                        id: *id,
                        title: model.title.clone(),
                        html,
                        plain_summary,
                    });
                    if let Some(pnote) = doc.presenter_note(*id) {
                        last.push_speaker_cue(&calc_ctx.resolve_inline_text(pnote));
                    }
                }
            }
            BlockNode::Table {
                id,
                title,
                headers,
                rows,
                ..
            } => {
                ensure_slide(&mut slides, &doc.title);
                if let Some(last) = slides.last_mut() {
                    let html = crate::model::lists::render_semantic_table_html(
                        title.as_deref(),
                        headers,
                        rows,
                    );
                    let plain_summary = crate::model::lists::render_semantic_table_plain_summary(
                        title.as_deref(),
                        headers,
                        rows,
                    );
                    if !plain_summary.trim().is_empty() {
                        last.push_script_note(plain_summary.clone());
                    }
                    last.slide_blocks.push(SlideBlock::SemanticTable {
                        id: *id,
                        title: title.clone().unwrap_or_else(|| "Table".into()),
                        html,
                        plain_summary,
                    });
                    if let Some(pnote) = doc.presenter_note(*id) {
                        last.push_speaker_cue(&calc_ctx.resolve_inline_text(pnote));
                    }
                }
            }
            BlockNode::StructuredList { id, list, .. } => {
                ensure_slide(&mut slides, &doc.title);
                if let Some(last) = slides.last_mut() {
                    let projected = crate::model::lists::project_list(list, None);
                    let table_html = crate::model::lists::render_list_table_html(&projected, false);
                    let cards_html = crate::model::lists::render_list_cards_html(&projected);
                    let plain_summary = crate::model::lists::render_list_plain_summary(list);
                    if !plain_summary.trim().is_empty() {
                        last.push_script_note(plain_summary.clone());
                    }
                    last.slide_blocks.push(SlideBlock::StructuredList {
                        id: *id,
                        title: list.title.clone(),
                        table_html,
                        cards_html,
                        plain_summary,
                    });
                    if let Some(pnote) = doc.presenter_note(*id) {
                        last.push_speaker_cue(&calc_ctx.resolve_inline_text(pnote));
                    }
                }
            }
            BlockNode::Media {
                id,
                media_id,
                alt,
                paper_url,
                ..
            } => {
                ensure_slide(&mut slides, &doc.title);
                if let Some(last) = slides.last_mut() {
                    if !alt.trim().is_empty() {
                        last.push_script_note(alt.clone());
                    }
                    last.slide_blocks.push(SlideBlock::Media {
                        id: *id,
                        media_id: media_id.clone(),
                        alt: alt.clone(),
                        paper_url: paper_url.clone(),
                    });
                    if let Some(pnote) = doc.presenter_note(*id) {
                        last.push_speaker_cue(&calc_ctx.resolve_inline_text(pnote));
                    }
                }
            }
            b => {
                ensure_slide(&mut slides, &doc.title);
                if let Some(last) = slides.last_mut() {
                    if vis == Visibility::OnlySlide {
                        if let Some(sb) = block_as_slide_block(b, &calc_ctx) {
                            last.slide_blocks.push(sb);
                        }
                    } else if let Some(note_text) = block_as_plain_text(b, &calc_ctx)
                        && !note_text.trim().is_empty()
                    {
                        last.push_script_note(note_text);
                    }
                    if let Some(pnote) = doc.presenter_note(b.id()) {
                        last.push_speaker_cue(&calc_ctx.resolve_inline_text(pnote));
                    }
                }
            }
        }
    }

    if slides.is_empty() {
        slides.push(Slide::empty(0, doc.title.clone(), 1));
    }
    slides
}

fn ensure_slide(slides: &mut Vec<Slide>, fallback_title: &str) {
    if slides.is_empty() {
        slides.push(Slide::empty(0, fallback_title.to_string(), 1));
    }
}

fn append_slide_body_html(
    out: &mut String,
    slide: &Slide,
    reveal_cls: &str,
    ratio: ScreenRatio,
    with_id: bool,
) {
    if !slide.title.is_empty() {
        let id_attr = if with_id {
            slide
                .heading_id
                .map(|id| format!(" id=\"odv-{}\" class=\"odv-block\"", id.0))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let lvl = slide.level.clamp(1, 5);
        out.push_str(&format!(
            "<h{lvl}{id_attr}>{}</h{lvl}>\n",
            escape_html(&slide.title)
        ));
    }
    for kp in &slide.keypoints {
        out.push_str(&format!(
            "<p class=\"slide-keypoint\">{}</p>\n",
            escape_html(kp)
        ));
    }
    if !slide.sub_items.is_empty() {
        out.push_str(&format!("<ul class=\"slide-subitems {reveal_cls}\">\n"));
        for item in &slide.sub_items {
            let clamped = item.level.clamp(3, 5);
            let id_attr = if with_id {
                format!(" id=\"odv-{}\"", item.id.0)
            } else {
                String::new()
            };
            let blk_cls = if with_id { " odv-block" } else { "" };
            out.push_str(&format!(
                "<li{id_attr} class=\"slide-sub-lvl-{clamped} slide-reveal-item{blk_cls}\">{}",
                escape_html(&item.text)
            ));
            if let Some(n) = &item.note {
                out.push_str(&format!(" — <em>{}</em>", escape_html(n)));
            }
            out.push_str("</li>\n");
        }
        out.push_str("</ul>\n");
    }
    for list in &slide.lists {
        let tag = if list.ordered { "ol" } else { "ul" };
        let id_attr = if with_id {
            format!(" id=\"odv-{}\"", list.id.0)
        } else {
            String::new()
        };
        let blk_cls = if with_id { " odv-block" } else { "" };
        out.push_str(&format!(
            "<{tag}{id_attr} class=\"slide-list {reveal_cls}{blk_cls}\">\n"
        ));
        for item in &list.items {
            out.push_str(&format!(
                "<li class=\"slide-reveal-item\">{}</li>\n",
                escape_html(item)
            ));
        }
        out.push_str(&format!("</{tag}>\n"));
    }
    for blk in &slide.slide_blocks {
        let id_attr = if with_id {
            format!(" id=\"odv-{}\"", blk.id().0)
        } else {
            String::new()
        };
        let blk_cls = if with_id { " odv-block" } else { "" };
        match blk {
            SlideBlock::Paragraph { text, .. } => {
                let cls_attr = if with_id { " class=\"odv-block\"" } else { "" };
                out.push_str(&format!(
                    "<p{id_attr}{cls_attr}>{}</p>\n",
                    escape_html(text)
                ));
            }
            SlideBlock::Blockquote { text, .. } => {
                let cls_attr = if with_id { " class=\"odv-block\"" } else { "" };
                out.push_str(&format!(
                    "<blockquote{id_attr}{cls_attr}>{}</blockquote>\n",
                    escape_html(text)
                ));
            }
            SlideBlock::Aside { title, body, .. } => {
                out.push_str(&format!(
                    "<aside{id_attr} class=\"slide-aside{blk_cls}\"><h4>{}</h4><p>{}</p></aside>\n",
                    escape_html(title),
                    escape_html(body)
                ));
            }
            SlideBlock::CalcTable { html, .. } | SlideBlock::SemanticTable { html, .. } => {
                if with_id {
                    out.push_str(&format!("<div{id_attr} class=\"odv-block\">{html}</div>\n"));
                } else {
                    out.push_str(html);
                }
            }
            SlideBlock::StructuredList {
                table_html,
                cards_html,
                ..
            } => {
                let inner = if ratio == ScreenRatio::MobilePortrait {
                    cards_html
                } else {
                    table_html
                };
                if with_id {
                    out.push_str(&format!(
                        "<div{id_attr} class=\"odv-block\">{inner}</div>\n"
                    ));
                } else {
                    out.push_str(inner);
                }
            }
            SlideBlock::Media {
                media_id,
                alt,
                paper_url,
                ..
            } => {
                let link = paper_url
                    .as_deref()
                    .filter(|u| !u.trim().is_empty())
                    .map(|u| {
                        format!(
                            " <span class=\"media-paper-link\">{}</span>",
                            escape_html(u)
                        )
                    })
                    .unwrap_or_default();
                let cls_attr = if with_id {
                    " class=\"odv-media odv-block\""
                } else {
                    " class=\"odv-media\""
                };
                out.push_str(&format!(
                    "<figure{id_attr}{cls_attr}><img src=\"medias/{}.avif\" alt=\"{}\" /><figcaption>{}{}</figcaption></figure>\n",
                    escape_html(media_id),
                    escape_html(alt),
                    escape_html(alt),
                    link
                ));
            }
        }
    }
}

/// Render a single slide for the interactive `odv-ui` Blitz viewport.
pub fn render_slide_stage_html(
    slides: &[Slide],
    active_index: usize,
    ratio: ScreenRatio,
    config: PresentationConfig,
    show_presenter_notes: bool,
) -> String {
    let total = slides.len().max(1);
    let idx = active_index.min(total - 1);
    let slide = &slides[idx];

    let (deck_ratio_cls, ratio_cls) = match ratio {
        ScreenRatio::Desktop16x9 => ("slide-deck-16x9", "slide-16x9"),
        ScreenRatio::MobilePortrait => ("slide-deck-portrait", "slide-portrait"),
    };
    let transition_cls = config.transition.css_class();
    let reveal_cls = config.list_reveal.css_class();

    let mut out = format!(
        "<section class=\"slide-deck {deck_ratio_cls}\">\n<article class=\"slide-card {ratio_cls} {transition_cls}\">\n"
    );
    out.push_str(&format!(
        "<p class=\"slide-counter\">{} / {}</p>\n",
        idx + 1,
        total
    ));
    append_slide_body_html(&mut out, slide, reveal_cls, ratio, true);
    out.push_str("</article>\n");

    if show_presenter_notes {
        out.push_str(&render_presenter_notes_panel_html(
            &slide.speaker_cues,
            &slide.script_notes,
        ));
    }

    out.push_str("</section>\n");
    out
}

/// Export a self-contained public HTML presentation (< 30 KB runtime)
/// with GDPR physical purge (`OnlyPrint`, `OnlyWeb`, `OnlyEpub`, `OnlyMindMap` stripped)
/// and strict separation from presenter notes (zero speaker cues or script prose leaked).
pub fn export_standalone_html(doc: &DocumentAst, ratio: ScreenRatio) -> String {
    let slides = build_slides(doc);
    let ratio_cls = match ratio {
        ScreenRatio::Desktop16x9 => "slide-16x9",
        ScreenRatio::MobilePortrait => "slide-portrait",
    };
    let transition_cls = doc.presentation.transition.css_class();
    let reveal_cls = doc.presentation.list_reveal.css_class();
    let nav_hint = tr("← / → / Space: navigate | R: 16:9 / Portrait");

    let mut slides_html = String::new();
    for (i, slide) in slides.iter().enumerate() {
        let active = if i == 0 { " active" } else { "" };
        slides_html.push_str(&format!(
            "<section class=\"slide-card {ratio_cls} {transition_cls}{active}\" data-idx=\"{i}\">\n"
        ));
        slides_html.push_str(&format!(
            "<p class=\"slide-counter\">{} / {}</p>\n",
            i + 1,
            slides.len()
        ));
        append_slide_body_html(&mut slides_html, slide, reveal_cls, ratio, false);
        slides_html.push_str("</section>\n");
    }

    format!(
        r#"<!DOCTYPE html>
<html lang="{lang}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{title}</title>
<style>
:root{{--bg:#0f172a;--surface:#1e293b;--ink:#f8fafc;--accent:#38bdf8;--dur:{dur}ms}}
*{{box-sizing:border-box}}
body{{margin:0;min-height:100vh;display:grid;place-items:center;background:var(--bg);color:var(--ink);font-family:system-ui,sans-serif;padding:1.25rem}}
.slide-card{{display:none;flex-direction:column;justify-content:center;padding:2.25rem;background:var(--surface);border:2px solid var(--accent);border-radius:12px;overflow:hidden}}
.slide-card.active{{display:flex}}
.slide-16x9{{width:min(94vw,960px);aspect-ratio:16/9}}
.slide-portrait{{width:min(94vw,410px);aspect-ratio:9/16;padding:1.5rem}}
.slide-counter{{font-size:.85rem;opacity:.65;margin:0 0 .85rem}}
h1,h2{{color:var(--accent);margin:0 0 .85rem;line-height:1.2}}
.slide-keypoint{{font-size:1.2rem;border-left:4px solid var(--accent);padding-left:1rem}}
.slide-subitems,.slide-list{{margin-top:.85rem;padding-left:1.3rem;line-height:1.45}}
.slide-sub-lvl-3{{margin-left:0;font-size:1.12rem;font-weight:600;margin-top:.4rem}}
.slide-sub-lvl-4{{margin-left:1.4rem;font-size:1rem;font-weight:500;opacity:.92;margin-top:.25rem}}
.slide-sub-lvl-5{{margin-left:2.8rem;font-size:.9rem;font-weight:400;opacity:.82;list-style-type:circle;margin-top:.15rem}}
blockquote{{margin:.8rem 0;padding:.6rem 1rem;border-left:4px solid var(--accent);background:rgba(15,23,42,.55)}}
.slide-aside{{margin-top:.8rem;padding:.7rem 1rem;border:1px solid var(--accent);border-radius:8px}}
.slide-aside h4{{margin:0 0 .25rem;color:var(--accent)}}
.nav-hint{{position:fixed;bottom:10px;right:16px;font-size:.78rem;opacity:.6}}
@keyframes odv-fade-in{{from{{opacity:0}}to{{opacity:1}}}}
@keyframes odv-push-left{{from{{opacity:0;transform:translateX(36px)}}to{{opacity:1;transform:none}}}}
@keyframes odv-push-up{{from{{opacity:0;transform:translateY(28px)}}to{{opacity:1;transform:none}}}}
@keyframes odv-zoom-in{{from{{opacity:0;transform:scale(.94)}}to{{opacity:1;transform:scale(1)}}}}
@keyframes odv-uncover{{from{{opacity:.2;transform:translateX(-24px)}}to{{opacity:1;transform:none}}}}
@keyframes odv-wipe{{from{{clip-path:inset(0 100% 0 0)}}to{{clip-path:inset(0 0 0 0)}}}}
.slide-trans-fade.active{{animation:odv-fade-in var(--dur) ease-out}}
.slide-trans-push-left.active{{animation:odv-push-left var(--dur) ease-out}}
.slide-trans-push-up.active{{animation:odv-push-up var(--dur) ease-out}}
.slide-trans-zoom-in.active{{animation:odv-zoom-in var(--dur) ease-out}}
.slide-trans-uncover.active{{animation:odv-uncover var(--dur) ease-out}}
.slide-trans-wipe.active{{animation:odv-wipe var(--dur) ease-out}}
.reveal-fade-step .slide-reveal-item,.reveal-slide-up .slide-reveal-item{{opacity:0;transition:opacity .24s ease,transform .24s ease}}
.reveal-slide-up .slide-reveal-item{{transform:translateY(10px)}}
.reveal-highlight .slide-reveal-item{{opacity:.38;transition:opacity .24s ease,color .24s ease}}
.reveal-fade-step .slide-reveal-item.is-revealed,.reveal-slide-up .slide-reveal-item.is-revealed{{opacity:1;transform:none}}
.reveal-highlight .slide-reveal-item.is-revealed{{opacity:1;color:var(--accent)}}
@media(prefers-reduced-motion:reduce){{.slide-card.active{{animation:none}}.slide-reveal-item{{opacity:1!important;transform:none!important;transition:none!important}}}}
</style>
</head>
<body>
{slides_html}
<div class="nav-hint">{nav_hint}</div>
<script>
(()=>{{const s=[...document.querySelectorAll('.slide-card')];let i=0;
const items=k=>[...s[k].querySelectorAll('.slide-reveal-item')].filter(e=>!e.closest('.reveal-all'));
const show=(k,all)=>{{i=Math.max(0,Math.min(s.length-1,k));s.forEach((e,j)=>e.classList.toggle('active',j===i));if(all!==undefined)items(i).forEach(e=>e.classList.toggle('is-revealed',all))}};
const next=()=>{{const u=items(i).find(e=>!e.classList.contains('is-revealed'));if(u)u.classList.add('is-revealed');else if(i+1<s.length)show(i+1,false)}};
const prev=()=>{{const r=items(i).filter(e=>e.classList.contains('is-revealed'));if(r.length)r[r.length-1].classList.remove('is-revealed');else if(i>0)show(i-1,true)}};
addEventListener('keydown',e=>{{if(e.key==='ArrowRight'||e.key===' ')next();else if(e.key==='ArrowLeft')prev();else if(e.key==='r'||e.key==='R')s.forEach(c=>{{c.classList.toggle('slide-16x9');c.classList.toggle('slide-portrait')}})}})}})();
</script>
</body>
</html>"#,
        lang = escape_html(&doc.language),
        title = escape_html(&doc.title),
        dur = doc.presentation.duration_ms,
        nav_hint = escape_html(&nav_hint),
    )
}

fn block_as_plain_text(
    block: &BlockNode,
    calc_ctx: &crate::model::calc::CalcDocumentContext,
) -> Option<String> {
    match block {
        BlockNode::Paragraph { children, .. } | BlockNode::Blockquote { children, .. } => {
            Some(calc_ctx.resolve_inline_text(&plain_inlines(children)))
        }
        BlockNode::Aside {
            title, children, ..
        } => Some(format!(
            "{title} : {}",
            calc_ctx.resolve_inline_text(&plain_inlines(children))
        )),
        BlockNode::List { items, .. } => {
            let joined: Vec<String> = items
                .iter()
                .map(|it| calc_ctx.resolve_inline_text(&plain_inlines(it)))
                .collect();
            Some(joined.join(" • "))
        }
        _ => None,
    }
}

fn block_as_slide_block(
    block: &BlockNode,
    calc_ctx: &crate::model::calc::CalcDocumentContext,
) -> Option<SlideBlock> {
    match block {
        BlockNode::Paragraph { id, children, .. } => Some(SlideBlock::Paragraph {
            id: *id,
            text: calc_ctx.resolve_inline_text(&plain_inlines(children)),
        }),
        BlockNode::Blockquote { id, children, .. } => Some(SlideBlock::Blockquote {
            id: *id,
            text: calc_ctx.resolve_inline_text(&plain_inlines(children)),
        }),
        BlockNode::Aside {
            id,
            title,
            children,
            ..
        } => Some(SlideBlock::Aside {
            id: *id,
            title: title.clone(),
            body: calc_ctx.resolve_inline_text(&plain_inlines(children)),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contract_slide_splitting_and_presenter_notes_mapping() {
        let mut doc = DocumentAst::new("Keynote", "fr");
        doc.push_heading(1, "Slide 1", Some("Point clé 1".into()));
        doc.push_paragraph("Explication orateur 1", Visibility::All);
        doc.push_heading(3, "Sous-point 1.1", Some("Détail".into()));
        doc.push_heading(2, "Slide 2", Some("Point clé 2".into()));
        doc.push_paragraph("Explication orateur 2", Visibility::All);

        let slides = build_slides(&doc);
        assert_eq!(slides.len(), 2);
        assert_eq!(slides[0].title, "Slide 1");
        assert_eq!(slides[0].keypoints, vec!["Point clé 1"]);
        assert_eq!(slides[0].sub_items.len(), 1);
        assert_eq!(slides[0].presenter_notes, vec!["Explication orateur 1"]);
        assert_eq!(slides[1].title, "Slide 2");
        assert_eq!(slides[1].presenter_notes, vec!["Explication orateur 2"]);

        let mut doc_sub = DocumentAst::new("Hierarchy", "fr");
        doc_sub.push_heading(1, "Titre", None);
        doc_sub.push_heading(3, "Niv 3", None);
        doc_sub.push_heading(4, "Niv 4", None);
        doc_sub.push_heading(5, "Niv 5", None);
        let slides_sub = build_slides(&doc_sub);
        let stage = render_slide_stage_html(
            &slides_sub,
            0,
            ScreenRatio::Desktop16x9,
            doc_sub.presentation,
            false,
        );
        assert!(stage.contains("slide-sub-lvl-3"));
        assert!(stage.contains("slide-sub-lvl-4"));
        assert!(stage.contains("slide-sub-lvl-5"));
    }

    #[test]
    fn contract_standalone_html_export_under_30kb_and_gdpr_purged() {
        let mut doc = DocumentAst::new("Confidential Pitch", "fr");
        doc.presentation.transition = SlideTransition::PushLeft;
        doc.presentation.list_reveal = ListReveal::SlideUpStep;
        let h1 = doc.push_heading(1, "Offre Publique", Some("Synthèse".into()));
        doc.set_presenter_note(h1, Some("PRIVATE_SPEAKER_CUE_01".into()));
        doc.push_paragraph("SECRET_POSTAL_ADDRESS_LRAR", Visibility::OnlyPrint);
        doc.push_paragraph("SECRET_WEB_ONLY_BLOCK", Visibility::OnlyWeb);
        doc.push_paragraph("SECRET_EPUB_ONLY_BLOCK", Visibility::OnlyEpub);
        doc.push_heading_with_visibility(2, "BROUILLON_FLOTTANT", None, Visibility::OnlyMindMap);
        doc.push_paragraph("SPEAKER_PROSE_ONLY_SCRIPT", Visibility::All);
        doc.push_list(
            false,
            vec!["Point public A".into(), "Point public B".into()],
            Visibility::All,
        );
        let bq_id = doc.alloc_id();
        doc.blocks.push(BlockNode::Blockquote {
            id: bq_id,
            children: vec![crate::ast::InlineNode::Text {
                text: "Citation publique".into(),
            }],
            visibility: Visibility::All,
        });
        doc.push_heading(2, "Deuxième écran", None);
        doc.push_list(
            true,
            vec!["Étape 1".into(), "Étape 2".into()],
            Visibility::All,
        );

        for ratio in [ScreenRatio::Desktop16x9, ScreenRatio::MobilePortrait] {
            let html = export_standalone_html(&doc, ratio);
            assert!(
                html.len() < 30 * 1024,
                "Standalone HTML runtime ({ratio:?}) must stay < 30 KB, got {} bytes",
                html.len()
            );
            assert!(html.contains("Offre Publique"));
            assert!(html.contains("Point public A"));
            assert!(html.contains("Citation publique"));
            assert!(html.contains("slide-trans-push-left"));
            assert!(html.contains("reveal-slide-up"));
            // Strict GDPR physical purge
            assert!(!html.contains("SECRET_POSTAL_ADDRESS_LRAR"));
            assert!(!html.contains("SECRET_WEB_ONLY_BLOCK"));
            assert!(!html.contains("SECRET_EPUB_ONLY_BLOCK"));
            assert!(!html.contains("BROUILLON_FLOTTANT"));
            // Strict separation: speaker cues & prose paragraphs must NEVER appear in public HTML
            assert!(!html.contains("PRIVATE_SPEAKER_CUE_01"));
            assert!(!html.contains("SPEAKER_PROSE_ONLY_SCRIPT"));
        }
    }

    #[test]
    fn contract_presenter_notes_separation_and_speaker_export() {
        use crate::projection::presenter_notes::{
            export_presenter_notes_html, render_presenter_notes_view_html,
        };

        let mut doc = DocumentAst::new("Keynote", "fr");
        let h1 = doc.push_heading(1, "Vision", Some("3 points clés".into()));
        doc.set_presenter_note(h1, Some("CUE_TIMING_2MIN".into()));
        doc.push_paragraph("PROSE_SPEAKER_SCRIPT", Visibility::All);
        doc.push_paragraph("SECRET_LRAR_ADDRESS", Visibility::OnlyPrint);

        let slides = build_slides(&doc);
        assert_eq!(slides.len(), 1);
        assert_eq!(slides[0].speaker_cues, vec!["CUE_TIMING_2MIN"]);
        assert_eq!(slides[0].script_notes, vec!["PROSE_SPEAKER_SCRIPT"]);

        let public_stage = render_slide_stage_html(
            &slides,
            0,
            ScreenRatio::MobilePortrait,
            doc.presentation,
            false,
        );
        assert!(public_stage.contains("slide-portrait"));
        assert!(!public_stage.contains("CUE_TIMING_2MIN"));
        assert!(!public_stage.contains("PROSE_SPEAKER_SCRIPT"));
        assert!(!public_stage.contains("SECRET_LRAR_ADDRESS"));

        let speaker_stage = render_slide_stage_html(
            &slides,
            0,
            ScreenRatio::MobilePortrait,
            doc.presentation,
            true,
        );
        assert!(speaker_stage.contains("CUE_TIMING_2MIN"));
        assert!(speaker_stage.contains("PROSE_SPEAKER_SCRIPT"));
        assert!(!speaker_stage.contains("SECRET_LRAR_ADDRESS"));

        let notes_view = render_presenter_notes_view_html(&doc);
        assert!(notes_view.contains("CUE_TIMING_2MIN"));
        assert!(notes_view.contains("PROSE_SPEAKER_SCRIPT"));
        assert!(!notes_view.contains("SECRET_LRAR_ADDRESS"));

        let notes_html = export_presenter_notes_html(&doc);
        assert!(notes_html.contains("CUE_TIMING_2MIN"));
        assert!(notes_html.contains("PROSE_SPEAKER_SCRIPT"));
        assert!(!notes_html.contains("SECRET_LRAR_ADDRESS"));
    }

    #[test]
    fn contract_transitions_and_reveal_css_roundtrip_and_undo() {
        use crate::commands::{Command, CommandOutcome};
        use crate::editor::EditorState;
        use crate::format::OdvPackage;

        let css = include_str!("../../../../styles/presentation.css");
        for t in SlideTransition::ALL {
            assert!(
                css.contains(t.css_class()),
                "presentation.css must define .{}",
                t.css_class()
            );
        }
        for r in ListReveal::ALL {
            assert!(
                css.contains(r.css_class()),
                "presentation.css must define .{}",
                r.css_class()
            );
        }

        let mut doc = DocumentAst::new("Transitions", "fr");
        doc.push_heading(1, "Intro", None);
        let mut editor = EditorState::new(doc);

        assert_eq!(
            editor.apply(Command::SetSlideTransition {
                transition: SlideTransition::Wipe
            }),
            CommandOutcome::Applied
        );
        assert_eq!(
            editor.apply(Command::SetListReveal {
                reveal: ListReveal::HighlightStep
            }),
            CommandOutcome::Applied
        );
        assert_eq!(
            editor.document().presentation.transition,
            SlideTransition::Wipe
        );
        assert_eq!(
            editor.document().presentation.list_reveal,
            ListReveal::HighlightStep
        );

        // .odv ZIP round-trip preserves presentation config
        let pkg = OdvPackage::new(editor.document().clone());
        let bytes = pkg.write_to_bytes().expect("zip write");
        let restored = OdvPackage::read_from_bytes(&bytes).expect("zip read");
        assert_eq!(
            restored.document.presentation,
            editor.document().presentation
        );

        // Undo reverts list reveal then transition
        assert_eq!(editor.apply(Command::Undo), CommandOutcome::Applied);
        assert_eq!(
            editor.document().presentation.list_reveal,
            ListReveal::FadeStep
        );
        assert_eq!(editor.apply(Command::Undo), CommandOutcome::Applied);
        assert_eq!(
            editor.document().presentation.transition,
            SlideTransition::Fade
        );
    }
}
