use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::model::calc::{CalcDocumentContext, CalcModel, project_table, render_calc_table_html};
use crate::model::lists::{
    StructuredList, project_list, render_list_cards_html, render_list_table_html,
    render_semantic_table_html,
};

pub const CURRENT_SCHEMA_VERSION: u32 = 1;

/// Stable node identifier independent of slice indices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NodeId(pub u64);

/// Target visibility scope for multi-support publishing and GDPR physical purge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Visibility {
    #[default]
    All,
    OnlyPrint,
    OnlyWeb,
    OnlyEpub,
    OnlySlide,
    OnlyMindMap,
}

/// Optional editorial workflow status on a Mind Map heading (never printed in ODT).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TopicStatus {
    Draft,
    Review,
    Done,
}

/// Target medium for an explicit page/screen break.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BreakTarget {
    Print,
    Screen,
}

/// Screen transition scheme inspired by `deckcraft/crates/model/src/anim.rs`,
/// translated into pure CSS classes without absolute X/Y templates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SlideTransition {
    None,
    #[default]
    Fade,
    PushLeft,
    PushUp,
    ZoomIn,
    Uncover,
    Wipe,
}

impl SlideTransition {
    pub const ALL: [Self; 7] = [
        Self::None,
        Self::Fade,
        Self::PushLeft,
        Self::PushUp,
        Self::ZoomIn,
        Self::Uncover,
        Self::Wipe,
    ];

    pub fn css_class(self) -> &'static str {
        match self {
            Self::None => "slide-trans-none",
            Self::Fade => "slide-trans-fade",
            Self::PushLeft => "slide-trans-push-left",
            Self::PushUp => "slide-trans-push-up",
            Self::ZoomIn => "slide-trans-zoom-in",
            Self::Uncover => "slide-trans-uncover",
            Self::Wipe => "slide-trans-wipe",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Fade => "Fade",
            Self::PushLeft => "Push left",
            Self::PushUp => "Push up",
            Self::ZoomIn => "Zoom in",
            Self::Uncover => "Uncover",
            Self::Wipe => "Wipe",
        }
    }
}

/// Progressive list item appearance mode in Presentation view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ListReveal {
    AllAtOnce,
    #[default]
    FadeStep,
    SlideUpStep,
    HighlightStep,
}

impl ListReveal {
    pub const ALL: [Self; 4] = [
        Self::AllAtOnce,
        Self::FadeStep,
        Self::SlideUpStep,
        Self::HighlightStep,
    ];

    pub fn css_class(self) -> &'static str {
        match self {
            Self::AllAtOnce => "reveal-all",
            Self::FadeStep => "reveal-fade-step",
            Self::SlideUpStep => "reveal-slide-up",
            Self::HighlightStep => "reveal-highlight",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::AllAtOnce => "All at once",
            Self::FadeStep => "Fade step",
            Self::SlideUpStep => "Slide up",
            Self::HighlightStep => "Highlight",
        }
    }
}

/// Semantic presentation transition & list reveal configuration stored in `.odv`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresentationConfig {
    #[serde(default)]
    pub transition: SlideTransition,
    #[serde(default)]
    pub list_reveal: ListReveal,
    #[serde(default = "default_transition_duration_ms")]
    pub duration_ms: u16,
    #[serde(default = "default_step_delay_ms")]
    pub step_delay_ms: u16,
}

fn default_transition_duration_ms() -> u16 {
    320
}

fn default_step_delay_ms() -> u16 {
    140
}

impl Default for PresentationConfig {
    fn default() -> Self {
        Self {
            transition: SlideTransition::default(),
            list_reveal: ListReveal::default(),
            duration_ms: default_transition_duration_ms(),
            step_delay_ms: default_step_delay_ms(),
        }
    }
}

impl PresentationConfig {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Semantic projection mode for the single-source document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    MindMap,
    Document,
    Epub,
    Presentation,
    PresenterNotes,
    Web,
}

/// Semantic inline span inside a block (no arbitrary formatting).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InlineNode {
    Text { text: String },
    Strong { children: Vec<InlineNode> },
    Emphasis { children: Vec<InlineNode> },
    Code { text: String },
}

/// Semantic block node allowed by the guard rails (no arbitrary div/span).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BlockNode {
    Heading {
        id: NodeId,
        level: u8,
        children: Vec<InlineNode>,
        #[serde(default)]
        note: Option<String>,
        #[serde(default)]
        collapsed: bool,
        #[serde(default)]
        status: Option<TopicStatus>,
        #[serde(default)]
        visibility: Visibility,
    },
    Paragraph {
        id: NodeId,
        children: Vec<InlineNode>,
        #[serde(default)]
        visibility: Visibility,
    },
    Blockquote {
        id: NodeId,
        children: Vec<InlineNode>,
        #[serde(default)]
        visibility: Visibility,
    },
    List {
        id: NodeId,
        ordered: bool,
        items: Vec<Vec<InlineNode>>,
        #[serde(default)]
        visibility: Visibility,
    },
    Aside {
        id: NodeId,
        kind: String,
        title: String,
        children: Vec<InlineNode>,
        #[serde(default)]
        visibility: Visibility,
    },
    Media {
        id: NodeId,
        media_id: String,
        alt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        paper_url: Option<String>,
        #[serde(default)]
        visibility: Visibility,
    },
    Calc {
        id: NodeId,
        model: CalcModel,
        #[serde(default)]
        visibility: Visibility,
    },
    Table {
        id: NodeId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default)]
        headers: Vec<String>,
        #[serde(default)]
        rows: Vec<Vec<String>>,
        #[serde(default)]
        visibility: Visibility,
    },
    StructuredList {
        id: NodeId,
        list: StructuredList,
        #[serde(default)]
        visibility: Visibility,
    },
    PageBreak {
        id: NodeId,
        target: BreakTarget,
    },
    ThematicBreak {
        id: NodeId,
    },
}

impl BlockNode {
    pub fn id(&self) -> NodeId {
        match self {
            Self::Heading { id, .. }
            | Self::Paragraph { id, .. }
            | Self::Blockquote { id, .. }
            | Self::List { id, .. }
            | Self::Aside { id, .. }
            | Self::Media { id, .. }
            | Self::Calc { id, .. }
            | Self::Table { id, .. }
            | Self::StructuredList { id, .. }
            | Self::PageBreak { id, .. }
            | Self::ThematicBreak { id } => *id,
        }
    }

    pub fn visibility(&self) -> Visibility {
        match self {
            Self::Heading { visibility, .. }
            | Self::Paragraph { visibility, .. }
            | Self::Blockquote { visibility, .. }
            | Self::List { visibility, .. }
            | Self::Aside { visibility, .. }
            | Self::Media { visibility, .. }
            | Self::Calc { visibility, .. }
            | Self::Table { visibility, .. }
            | Self::StructuredList { visibility, .. } => *visibility,
            Self::PageBreak { .. } => Visibility::All,
            Self::ThematicBreak { .. } => Visibility::All,
        }
    }

    pub fn set_visibility(&mut self, next: Visibility) -> bool {
        match self {
            Self::Heading { visibility, .. }
            | Self::Paragraph { visibility, .. }
            | Self::Blockquote { visibility, .. }
            | Self::List { visibility, .. }
            | Self::Aside { visibility, .. }
            | Self::Media { visibility, .. }
            | Self::Calc { visibility, .. }
            | Self::Table { visibility, .. }
            | Self::StructuredList { visibility, .. } => {
                if *visibility == next {
                    false
                } else {
                    *visibility = next;
                    true
                }
            }
            Self::PageBreak { .. } | Self::ThematicBreak { .. } => false,
        }
    }

    pub fn note(&self) -> Option<&str> {
        match self {
            Self::Heading { note, .. } => note.as_deref(),
            _ => None,
        }
    }

    pub fn kind_label(&self) -> &'static str {
        match self {
            Self::Heading { level, .. } => match *level {
                1 => "Heading 1",
                2 => "Heading 2",
                3 => "Heading 3",
                4 => "Heading 4",
                _ => "Heading 5",
            },
            Self::Paragraph { .. } => "Paragraph",
            Self::Blockquote { .. } => "Blockquote",
            Self::List { ordered: false, .. } => "Bullet list",
            Self::List { ordered: true, .. } => "Numbered list",
            Self::Aside { .. } => "Callout",
            Self::Media { .. } => "Media",
            Self::Calc { .. } => "Calculation",
            Self::Table { .. } => "Table",
            Self::StructuredList { .. } => "Structured List",
            Self::PageBreak { .. } => "Page break",
            Self::ThematicBreak { .. } => "Separator",
        }
    }
}

/// Lightweight derived node for Mind Map projection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MindMapItem {
    pub id: NodeId,
    pub level: u8,
    pub title: String,
    pub note: Option<String>,
    pub collapsed: bool,
    pub status: Option<TopicStatus>,
    pub start_index: usize,
    pub end_index_exclusive: usize,
}

/// Root semantic document AST (Option A: flat ordered block list with stable NodeIds).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentAst {
    pub schema_version: u32,
    pub next_node_id: u64,
    pub title: String,
    #[serde(default)]
    pub author: String,
    pub language: String,
    pub blocks: Vec<BlockNode>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub presenter_notes: BTreeMap<u64, String>,
    #[serde(default, skip_serializing_if = "PresentationConfig::is_default")]
    pub presentation: PresentationConfig,
}

impl DocumentAst {
    pub fn new(title: impl Into<String>, language: impl Into<String>) -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            next_node_id: 1,
            title: title.into(),
            author: String::new(),
            language: language.into(),
            blocks: Vec::new(),
            presenter_notes: BTreeMap::new(),
            presentation: PresentationConfig::default(),
        }
    }

    pub fn presenter_note(&self, id: NodeId) -> Option<&str> {
        self.presenter_notes.get(&id.0).map(String::as_str)
    }

    pub fn set_presenter_note(&mut self, id: NodeId, note: Option<String>) -> bool {
        let normalized = note.and_then(|s| (!s.trim().is_empty()).then_some(s));
        match normalized {
            Some(text) => {
                if self.presenter_notes.get(&id.0) == Some(&text) {
                    false
                } else {
                    self.presenter_notes.insert(id.0, text);
                    true
                }
            }
            None => self.presenter_notes.remove(&id.0).is_some(),
        }
    }

    pub fn alloc_id(&mut self) -> NodeId {
        let id = NodeId(self.next_node_id);
        self.next_node_id += 1;
        id
    }

    pub fn push_heading(
        &mut self,
        level: u8,
        text: impl Into<String>,
        note: Option<String>,
    ) -> NodeId {
        self.push_heading_with_visibility(level, text, note, Visibility::All)
    }

    pub fn push_heading_with_visibility(
        &mut self,
        level: u8,
        text: impl Into<String>,
        note: Option<String>,
        visibility: Visibility,
    ) -> NodeId {
        let id = self.alloc_id();
        self.blocks.push(BlockNode::Heading {
            id,
            level: level.clamp(1, 5),
            children: vec![InlineNode::Text { text: text.into() }],
            note,
            collapsed: false,
            status: None,
            visibility,
        });
        id
    }

    pub fn push_paragraph(&mut self, text: impl Into<String>, visibility: Visibility) -> NodeId {
        let id = self.alloc_id();
        self.blocks.push(BlockNode::Paragraph {
            id,
            children: vec![InlineNode::Text { text: text.into() }],
            visibility,
        });
        id
    }

    pub fn push_page_break(&mut self, target: BreakTarget) -> NodeId {
        let id = self.alloc_id();
        self.blocks.push(BlockNode::PageBreak { id, target });
        id
    }

    pub fn push_list(
        &mut self,
        ordered: bool,
        items: Vec<String>,
        visibility: Visibility,
    ) -> NodeId {
        let id = self.alloc_id();
        let item_inlines = items
            .into_iter()
            .map(|text| vec![InlineNode::Text { text }])
            .collect();
        self.blocks.push(BlockNode::List {
            id,
            ordered,
            items: item_inlines,
            visibility,
        });
        id
    }

    pub fn push_thematic_break(&mut self) -> NodeId {
        let id = self.alloc_id();
        self.blocks.push(BlockNode::ThematicBreak { id });
        id
    }

    pub fn push_media(
        &mut self,
        media_id: impl Into<String>,
        alt: impl Into<String>,
        paper_url: Option<String>,
        visibility: Visibility,
    ) -> NodeId {
        let id = self.alloc_id();
        self.blocks.push(BlockNode::Media {
            id,
            media_id: media_id.into(),
            alt: alt.into(),
            paper_url,
            visibility,
        });
        id
    }

    pub fn push_calc(&mut self, model: CalcModel, visibility: Visibility) -> NodeId {
        let id = self.alloc_id();
        self.blocks.push(BlockNode::Calc {
            id,
            model,
            visibility,
        });
        id
    }

    pub fn push_table(
        &mut self,
        title: Option<String>,
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
        visibility: Visibility,
    ) -> NodeId {
        let id = self.alloc_id();
        self.blocks.push(BlockNode::Table {
            id,
            title,
            headers,
            rows,
            visibility,
        });
        id
    }

    pub fn push_structured_list(&mut self, list: StructuredList, visibility: Visibility) -> NodeId {
        let id = self.alloc_id();
        self.blocks.push(BlockNode::StructuredList {
            id,
            list,
            visibility,
        });
        id
    }

    pub fn index_of(&self, id: NodeId) -> Option<usize> {
        self.blocks.iter().position(|b| b.id() == id)
    }

    pub fn block_mut(&mut self, id: NodeId) -> Option<&mut BlockNode> {
        self.blocks.iter_mut().find(|b| b.id() == id)
    }

    /// Derive the Mind Map outline: only headings (`h1`-`h5`) and their short notes.
    /// Page breaks and body paragraphs are invisible here, while each item tracks
    /// the full contiguous slice `[start_index..end_index_exclusive]` of attached blocks.
    pub fn mindmap_outline(&self) -> Vec<MindMapItem> {
        let mut items = Vec::new();
        for (idx, block) in self.blocks.iter().enumerate() {
            if let BlockNode::Heading {
                id,
                level,
                children,
                note,
                collapsed,
                status,
                ..
            } = block
            {
                let mut end = self.blocks.len();
                for (j, next) in self.blocks.iter().enumerate().skip(idx + 1) {
                    if let BlockNode::Heading {
                        level: next_lvl, ..
                    } = next
                        && *next_lvl <= *level
                    {
                        end = j;
                        break;
                    }
                }
                items.push(MindMapItem {
                    id: *id,
                    level: *level,
                    title: plain_text_inlines(children),
                    note: note.clone(),
                    collapsed: *collapsed,
                    status: *status,
                    start_index: idx,
                    end_index_exclusive: end,
                });
            }
        }
        items
    }

    /// Move an entire Mind Map branch (heading + sub-headings + attached explanatory blocks
    /// and page breaks) to `target_block_index` in the flat block list.
    pub fn move_branch(&mut self, heading_id: NodeId, target_block_index: usize) -> bool {
        let Some(item) = self
            .mindmap_outline()
            .into_iter()
            .find(|it| it.id == heading_id)
        else {
            return false;
        };

        let start = item.start_index;
        let end = item.end_index_exclusive;
        if target_block_index >= start && target_block_index <= end {
            return false;
        }

        let branch: Vec<BlockNode> = self.blocks.drain(start..end).collect();
        let insert_at = if target_block_index > start {
            (target_block_index - branch.len()).min(self.blocks.len())
        } else {
            target_block_index.min(self.blocks.len())
        };
        self.blocks.splice(insert_at..insert_at, branch);
        true
    }

    /// Render semantic HTML for the requested view mode, enforcing GDPR physical purge
    /// for public/web/epub targets.
    pub fn to_semantic_html(&self, mode: ViewMode, title_label: &str, hint_label: &str) -> String {
        let calc_ctx = CalcDocumentContext::from_doc(self);
        let mut body = String::new();

        for block in &self.blocks {
            if !is_visible_in_mode(block.visibility(), mode) {
                continue;
            }

            match (mode, block) {
                // MindMap: headings + short annotations only; page breaks and body text are invisible.
                (
                    ViewMode::MindMap,
                    BlockNode::Heading {
                        level,
                        children,
                        note,
                        ..
                    },
                ) => {
                    let lvl = (*level).clamp(1, 5);
                    body.push_str(&format!(
                        "<h{lvl}>{}</h{lvl}>\n",
                        render_inlines_with_calc(children, &calc_ctx)
                    ));
                    if let Some(n) = note {
                        body.push_str(&format!(
                            "<aside class=\"mindmap-note\">{}</aside>\n",
                            escape_html(&calc_ctx.resolve_inline_text(n))
                        ));
                    }
                }
                (ViewMode::MindMap, _) => {}

                // Presentation main screen: headings + annotations (and OnlySlide blocks);
                // explanatory paragraphs act as presenter notes on the secondary screen.
                (
                    ViewMode::Presentation,
                    BlockNode::Heading {
                        level,
                        children,
                        note,
                        ..
                    },
                ) => {
                    let lvl = (*level).clamp(1, 5);
                    body.push_str(&format!(
                        "<h{lvl}>{}</h{lvl}>\n",
                        render_inlines_with_calc(children, &calc_ctx)
                    ));
                    if let Some(n) = note {
                        body.push_str(&format!(
                            "<p class=\"slide-keypoint\">{}</p>\n",
                            escape_html(&calc_ctx.resolve_inline_text(n))
                        ));
                    }
                }
                (
                    ViewMode::Presentation,
                    BlockNode::PageBreak {
                        target: BreakTarget::Screen,
                        ..
                    },
                ) => {
                    body.push_str("<hr class=\"screen-break\" />\n");
                }
                (
                    ViewMode::Presentation,
                    b @ (BlockNode::List { .. }
                    | BlockNode::Blockquote { .. }
                    | BlockNode::Calc { .. }
                    | BlockNode::Table { .. }
                    | BlockNode::StructuredList { .. }),
                ) => {
                    append_standard_block(&mut body, b, mode, &calc_ctx);
                }
                (ViewMode::Presentation, b) if b.visibility() == Visibility::OnlySlide => {
                    append_standard_block(&mut body, b, mode, &calc_ctx);
                }
                (ViewMode::Presentation, _) => {}

                // Presenter notes (secondary screen): heading context + explanatory text + speaker cues.
                (
                    ViewMode::PresenterNotes,
                    BlockNode::Heading {
                        id,
                        level,
                        children,
                        ..
                    },
                ) => {
                    let lvl = (*level).clamp(1, 5);
                    body.push_str(&format!(
                        "<h{lvl}>{}</h{lvl}>\n",
                        render_inlines_with_calc(children, &calc_ctx)
                    ));
                    if let Some(cue) = self.presenter_note(*id) {
                        body.push_str(&format!(
                            "<aside class=\"presenter-cue\">{}</aside>\n",
                            escape_html(&calc_ctx.resolve_inline_text(cue))
                        ));
                    }
                }
                (ViewMode::PresenterNotes, b) => {
                    append_standard_block(&mut body, b, mode, &calc_ctx);
                    if let Some(cue) = self.presenter_note(b.id()) {
                        body.push_str(&format!(
                            "<aside class=\"presenter-cue\">{}</aside>\n",
                            escape_html(&calc_ctx.resolve_inline_text(cue))
                        ));
                    }
                }

                // Document / Epub / Web
                (_, b) => {
                    append_standard_block(&mut body, b, mode, &calc_ctx);
                }
            }
        }

        format!(
            r#"<!DOCTYPE html>
<html lang="{lang}">
<head>
<meta charset="utf-8">
<title>{title}</title>
</head>
<body>
<main>
<header class="odv-toolbar">{title_label} — {hint_label}</header>
{body}
</main>
</body>
</html>"#,
            lang = escape_html(&self.language),
            title = escape_html(&self.title),
            title_label = escape_html(title_label),
            hint_label = escape_html(hint_label),
        )
    }
}

fn is_visible_in_mode(vis: Visibility, mode: ViewMode) -> bool {
    crate::projection::is_visibility_allowed_in_mode(vis, mode)
}

fn append_standard_block(
    body: &mut String,
    block: &BlockNode,
    mode: ViewMode,
    calc_ctx: &CalcDocumentContext,
) {
    match block {
        BlockNode::Heading {
            level, children, ..
        } => {
            let lvl = (*level).clamp(1, 5);
            body.push_str(&format!(
                "<h{lvl}>{}</h{lvl}>\n",
                render_inlines_with_calc(children, calc_ctx)
            ));
        }
        BlockNode::Paragraph { children, .. } => {
            body.push_str(&format!(
                "<p>{}</p>\n",
                render_inlines_with_calc(children, calc_ctx)
            ));
        }
        BlockNode::Blockquote { children, .. } => {
            body.push_str(&format!(
                "<blockquote>{}</blockquote>\n",
                render_inlines_with_calc(children, calc_ctx)
            ));
        }
        BlockNode::List { ordered, items, .. } => {
            let tag = if *ordered { "ol" } else { "ul" };
            body.push_str(&format!("<{tag}>\n"));
            for item in items {
                body.push_str(&format!(
                    "<li>{}</li>\n",
                    render_inlines_with_calc(item, calc_ctx)
                ));
            }
            body.push_str(&format!("</{tag}>\n"));
        }
        BlockNode::Aside {
            kind,
            title,
            children,
            ..
        } => {
            body.push_str(&format!(
                "<aside class=\"{}\"><h4>{}</h4><p>{}</p></aside>\n",
                escape_html(kind),
                escape_html(title),
                render_inlines_with_calc(children, calc_ctx)
            ));
        }
        BlockNode::Media {
            media_id,
            alt,
            paper_url,
            ..
        } => {
            let link = paper_url
                .as_deref()
                .filter(|u| !u.trim().is_empty())
                .map(|u| format!(" <a href=\"{0}\">{0}</a>", escape_html(u)))
                .unwrap_or_default();
            body.push_str(&format!(
                "<figure><img src=\"medias/{}.avif\" alt=\"{}\" /><figcaption>{}{}</figcaption></figure>\n",
                escape_html(media_id),
                escape_html(alt),
                escape_html(alt),
                link
            ));
        }
        BlockNode::Calc { model, .. } => {
            let table = project_table(model, &model.default_view);
            let compact = matches!(mode, ViewMode::Presentation);
            let xhtml = matches!(mode, ViewMode::Epub);
            body.push_str(&render_calc_table_html(&table, compact, xhtml));
        }
        BlockNode::Table {
            title,
            headers,
            rows,
            ..
        } => {
            body.push_str(&render_semantic_table_html(title.as_deref(), headers, rows));
        }
        BlockNode::StructuredList { list, .. } => {
            let projected = project_list(list, None);
            if matches!(mode, ViewMode::Epub) {
                body.push_str(&render_list_cards_html(&projected));
            } else {
                body.push_str(&render_list_table_html(&projected, false));
            }
        }
        BlockNode::PageBreak { target, .. } => match (target, mode) {
            (BreakTarget::Print, ViewMode::Document) => {
                body.push_str("<hr class=\"page-break\" />\n");
            }
            (BreakTarget::Screen, ViewMode::Presentation) => {
                body.push_str("<hr class=\"screen-break\" />\n");
            }
            _ => {}
        },
        BlockNode::ThematicBreak { .. } => {
            body.push_str("<hr />\n");
        }
    }
}

fn plain_text_inlines(nodes: &[InlineNode]) -> String {
    let mut out = String::new();
    for node in nodes {
        match node {
            InlineNode::Text { text } | InlineNode::Code { text } => out.push_str(text),
            InlineNode::Strong { children } | InlineNode::Emphasis { children } => {
                out.push_str(&plain_text_inlines(children));
            }
        }
    }
    out
}

fn render_inlines_with_calc(nodes: &[InlineNode], calc_ctx: &CalcDocumentContext) -> String {
    let mut out = String::new();
    for node in nodes {
        match node {
            InlineNode::Text { text } => {
                let resolved = calc_ctx.resolve_inline_text(text);
                out.push_str(&escape_html(&resolved));
            }
            InlineNode::Strong { children } => {
                out.push_str(&format!(
                    "<strong>{}</strong>",
                    render_inlines_with_calc(children, calc_ctx)
                ));
            }
            InlineNode::Emphasis { children } => {
                out.push_str(&format!(
                    "<em>{}</em>",
                    render_inlines_with_calc(children, calc_ctx)
                ));
            }
            InlineNode::Code { text } => {
                out.push_str(&format!("<code>{}</code>", escape_html(text)));
            }
        }
    }
    out
}

pub fn escape_html(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_semantic_html_without_arbitrary_divs() {
        let mut doc = DocumentAst::new("Sample", "en");
        doc.push_heading(1, "Chapter 1", None);
        let p_id = doc.alloc_id();
        doc.blocks.push(BlockNode::Paragraph {
            id: p_id,
            children: vec![InlineNode::Strong {
                children: vec![InlineNode::Text {
                    text: "Semantic".into(),
                }],
            }],
            visibility: Visibility::All,
        });

        let html = doc.to_semantic_html(ViewMode::Document, "ODV", "F2");
        assert!(html.contains("<h1>Chapter 1</h1>"));
        assert!(html.contains("<p><strong>Semantic</strong></p>"));
        assert!(!html.contains("<div"));
        assert!(!html.contains("<span"));
    }

    #[test]
    fn contract_mindmap_branch_move_preserves_attached_explanations_and_ignores_pagebreaks() {
        let mut doc = DocumentAst::new("Branch Move", "fr");
        let h1_a = doc.push_heading(1, "Part A", Some("Note A".into()));
        doc.push_paragraph("Explanation A", Visibility::All);
        doc.push_page_break(BreakTarget::Print);

        let h1_b = doc.push_heading(1, "Part B", Some("Note B".into()));
        doc.push_heading(2, "Sub B1", None);
        doc.push_paragraph("Explanation B1", Visibility::All);

        // Mind map must ignore page breaks and body paragraphs
        let mindmap_html = doc.to_semantic_html(ViewMode::MindMap, "ODV", "F2");
        assert!(!mindmap_html.contains("page-break"));
        assert!(!mindmap_html.contains("Explanation A"));
        assert!(mindmap_html.contains("Part A"));
        assert!(mindmap_html.contains("Note B"));

        // Move Part B (including Sub B1 + Explanation B1) before Part A
        assert!(doc.move_branch(h1_b, 0));

        let outline = doc.mindmap_outline();
        assert_eq!(outline.len(), 3);
        assert_eq!(outline[0].id, h1_b);
        assert_eq!(outline[1].title, "Sub B1");
        assert_eq!(outline[2].id, h1_a);

        // Explanatory text and page break stayed attached to their respective branches
        let doc_html = doc.to_semantic_html(ViewMode::Document, "ODV", "F2");
        let pos_b1 = doc_html.find("Explanation B1").unwrap();
        let pos_a = doc_html.find("Explanation A").unwrap();
        let pos_pb = doc_html.find("page-break").unwrap();
        assert!(pos_b1 < pos_a);
        assert!(pos_a < pos_pb);
    }

    #[test]
    fn contract_presentation_and_presenter_notes_separation() {
        let mut doc = DocumentAst::new("Keynote", "fr");
        doc.push_heading(1, "Vision", Some("3 key points on screen".into()));
        doc.push_paragraph(
            "Detailed speaker script for secondary monitor.",
            Visibility::All,
        );

        let slide_html = doc.to_semantic_html(ViewMode::Presentation, "ODV", "F2");
        assert!(slide_html.contains("<h1>Vision</h1>"));
        assert!(slide_html.contains("3 key points on screen"));
        assert!(!slide_html.contains("Detailed speaker script"));

        let notes_html = doc.to_semantic_html(ViewMode::PresenterNotes, "ODV", "F2");
        assert!(notes_html.contains("<h1>Vision</h1>"));
        assert!(notes_html.contains("Detailed speaker script for secondary monitor."));
    }

    #[test]
    fn contract_gdpr_physical_purge_on_web_export() {
        let mut doc = DocumentAst::new("Letter", "fr");
        doc.push_heading(1, "Notice", None);
        doc.push_paragraph("PRIVATE_HOME_ADDRESS_LRAR_12345", Visibility::OnlyPrint);
        doc.push_paragraph("Public summary", Visibility::All);

        let print_html = doc.to_semantic_html(ViewMode::Document, "ODV", "F2");
        assert!(print_html.contains("PRIVATE_HOME_ADDRESS_LRAR_12345"));

        let web_html = doc.to_semantic_html(ViewMode::Web, "ODV", "F2");
        assert!(!web_html.contains("PRIVATE_HOME_ADDRESS_LRAR_12345"));
        assert!(web_html.contains("Public summary"));

        let epub_html = doc.to_semantic_html(ViewMode::Epub, "ODV", "F2");
        assert!(!epub_html.contains("PRIVATE_HOME_ADDRESS_LRAR_12345"));
    }
}
