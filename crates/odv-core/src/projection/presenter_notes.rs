use super::presentation::build_slides;
use crate::ast::{DocumentAst, NodeId, escape_html};
use crate::i18n::tr;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresenterNoteCard {
    pub slide_index: usize,
    pub heading_id: Option<NodeId>,
    pub title: String,
    pub level: u8,
    pub speaker_cues: Vec<String>,
    pub script_notes: Vec<String>,
    pub notes: Vec<String>,
}

pub fn project_presenter_notes(doc: &DocumentAst) -> Vec<PresenterNoteCard> {
    build_slides(doc)
        .into_iter()
        .map(|s| PresenterNoteCard {
            slide_index: s.index,
            heading_id: s.heading_id,
            title: s.title,
            level: s.level,
            speaker_cues: s.speaker_cues,
            script_notes: s.script_notes,
            notes: s.presenter_notes,
        })
        .collect()
}

pub fn render_presenter_notes_panel_html(
    speaker_cues: &[String],
    script_notes: &[String],
) -> String {
    let heading = escape_html(&tr("Presenter Notes"));
    let mut out = format!("<aside class=\"presenter-notes\">\n<h4>{heading}</h4>\n");
    if speaker_cues.is_empty() && script_notes.is_empty() {
        out.push_str(&format!(
            "<p class=\"presenter-empty\">{}</p>\n",
            escape_html(&tr("(No presenter notes for this screen)"))
        ));
    } else {
        if !speaker_cues.is_empty() {
            out.push_str(&format!(
                "<div class=\"presenter-cues\">\n<h5>{}</h5>\n",
                escape_html(&tr("Speaker cues"))
            ));
            for cue in speaker_cues {
                out.push_str(&format!(
                    "<p class=\"presenter-cue\">{}</p>\n",
                    escape_html(cue)
                ));
            }
            out.push_str("</div>\n");
        }
        if !script_notes.is_empty() {
            out.push_str(&format!(
                "<div class=\"presenter-script\">\n<h5>{}</h5>\n",
                escape_html(&tr("Detailed script"))
            ));
            for note in script_notes {
                out.push_str(&format!("<p>{}</p>\n", escape_html(note)));
            }
            out.push_str("</div>\n");
        }
    }
    out.push_str("</aside>\n");
    out
}

pub fn render_presenter_notes_view_html(doc: &DocumentAst) -> String {
    let cards = project_presenter_notes(doc);
    let total = cards.len().max(1);
    let mut out = String::from("<section class=\"presenter-notes-deck\">\n");
    for card in &cards {
        out.push_str(&format!(
            "<article class=\"presenter-card\" data-slide=\"{}\">\n",
            card.slide_index
        ));
        out.push_str(&format!(
            "<p class=\"slide-counter\">{} / {}</p>\n",
            card.slide_index + 1,
            total
        ));
        if !card.title.is_empty() {
            let lvl = card.level.clamp(1, 5);
            out.push_str(&format!("<h{lvl}>{}</h{lvl}>\n", escape_html(&card.title)));
        }
        out.push_str(&render_presenter_notes_panel_html(
            &card.speaker_cues,
            &card.script_notes,
        ));
        out.push_str("</article>\n");
    }
    out.push_str("</section>\n");
    out
}

/// Export a standalone HTML speaker sheet (secondary screen only, GDPR-purged).
pub fn export_presenter_notes_html(doc: &DocumentAst) -> String {
    let body = render_presenter_notes_view_html(doc);
    let notes_title = tr("Presenter Notes");
    format!(
        r#"<!DOCTYPE html>
<html lang="{lang}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{title} — {notes_title}</title>
<style>
:root{{--bg:#0b1120;--surface:#1e293b;--ink:#f8fafc;--accent:#38bdf8;--border:#334155}}
*{{box-sizing:border-box}}
body{{margin:0;background:var(--bg);color:var(--ink);font-family:system-ui,sans-serif;padding:1.5rem}}
.presenter-notes-deck{{max-width:880px;margin:0 auto;display:flex;flex-direction:column;gap:1.25rem}}
.presenter-card{{padding:1.25rem 1.5rem;background:var(--surface);border:1px solid var(--border);border-radius:10px}}
.slide-counter{{font-size:.8rem;opacity:.65;margin:0 0 .5rem}}
h1,h2,h3,h4,h5{{color:var(--accent);margin:0 0 .5rem}}
.presenter-notes{{margin-top:.75rem;padding:.75rem 1rem;background:var(--bg);border:1px dashed var(--border);border-radius:8px}}
.presenter-cue{{border-left:3px solid var(--accent);padding-left:.75rem;font-weight:500}}
.presenter-empty{{opacity:.65;font-style:italic}}
</style>
</head>
<body>
{body}
</body>
</html>"#,
        lang = escape_html(&doc.language),
        title = escape_html(&doc.title),
        notes_title = escape_html(&notes_title),
    )
}
