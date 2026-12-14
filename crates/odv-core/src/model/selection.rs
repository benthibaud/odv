use crate::ast::{BlockNode, DocumentAst, InlineNode, NodeId, ViewMode};
use crate::projection::{is_block_visible_in_mode, plain_inlines, visible_editable_block_ids};

/// Caret position inside a specific block of the AST (UTF-8 char-boundary offset).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub block_id: NodeId,
    pub offset: usize,
}

/// Ordered selection span across one or multiple blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionSpan {
    pub start: Cursor,
    pub start_idx: usize,
    pub end: Cursor,
    pub end_idx: usize,
}

/// Unified selection model: a caret (`focus`) and an optional `anchor`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Option<Cursor>,
    pub focus: Option<Cursor>,
}

impl Selection {
    pub fn caret(block_id: NodeId, offset: usize) -> Self {
        Self {
            anchor: None,
            focus: Some(Cursor { block_id, offset }),
        }
    }

    pub fn from_first_block(doc: &DocumentAst) -> Self {
        let focus = doc
            .blocks
            .iter()
            .find(|b| is_focusable_block(b))
            .or_else(|| doc.blocks.first())
            .map(|b| Cursor {
                block_id: b.id(),
                offset: 0,
            });
        Self {
            anchor: None,
            focus,
        }
    }

    pub fn range(anchor: Cursor, focus: Cursor) -> Self {
        Self {
            anchor: Some(anchor),
            focus: Some(focus),
        }
    }

    pub fn select_all_in_block(doc: &DocumentAst, block_id: NodeId) -> Option<Self> {
        let idx = doc.index_of(block_id)?;
        let len = block_plain_len(&doc.blocks[idx]);
        Some(Self {
            anchor: Some(Cursor {
                block_id,
                offset: 0,
            }),
            focus: Some(Cursor {
                block_id,
                offset: len,
            }),
        })
    }

    /// Build an ordinary selection spanning from the start of the first visible editable block
    /// to the end of the last visible editable block in `mode`.
    pub fn select_all_in_view(doc: &DocumentAst, mode: ViewMode) -> Option<Self> {
        let visible_ids = visible_editable_block_ids(doc, mode);
        let first_id = *visible_ids.first()?;
        let last_id = *visible_ids.last()?;
        let last_idx = doc.index_of(last_id)?;
        let end_len = block_plain_len(&doc.blocks[last_idx]);
        Some(Self {
            anchor: Some(Cursor {
                block_id: first_id,
                offset: 0,
            }),
            focus: Some(Cursor {
                block_id: last_id,
                offset: end_len,
            }),
        })
    }

    /// Build an ordinary selection spanning from the start of the first editable block
    /// to the end of the last editable block in `ViewMode::Document`.
    pub fn select_all_document(doc: &DocumentAst) -> Option<Self> {
        Self::select_all_in_view(doc, ViewMode::Document)
    }

    pub fn is_empty(&self) -> bool {
        match (self.anchor, self.focus) {
            (Some(a), Some(f)) => a == f,
            _ => true,
        }
    }

    pub fn is_cross_block(&self) -> bool {
        self.anchor
            .zip(self.focus)
            .is_some_and(|(a, f)| a.block_id != f.block_id)
    }

    pub fn collapse_to_focus(&mut self) {
        self.anchor = None;
    }

    /// Return ordered `(start, end)` byte range of the active intra-block selection, if non-empty.
    pub fn intra_block_range(&self) -> Option<(usize, usize)> {
        let cur = self.focus?;
        let anchor = self.anchor?;
        if anchor.block_id != cur.block_id || anchor.offset == cur.offset {
            None
        } else {
            Some((anchor.offset.min(cur.offset), anchor.offset.max(cur.offset)))
        }
    }

    /// Resolve and order the selection span against the current document block order.
    pub fn ordered_span(&self, doc: &DocumentAst) -> Option<SelectionSpan> {
        let anchor = self.anchor?;
        let focus = self.focus?;
        if anchor == focus {
            return None;
        }
        let a_idx = doc.index_of(anchor.block_id)?;
        let f_idx = doc.index_of(focus.block_id)?;
        if a_idx < f_idx || (a_idx == f_idx && anchor.offset <= focus.offset) {
            Some(SelectionSpan {
                start: anchor,
                start_idx: a_idx,
                end: focus,
                end_idx: f_idx,
            })
        } else {
            Some(SelectionSpan {
                start: focus,
                start_idx: f_idx,
                end: anchor,
                end_idx: a_idx,
            })
        }
    }

    /// Return ordered `(start, end)` byte range selected inside `block_id`
    /// only if `block_id` is visible in `mode`.
    pub fn block_range_in_view(
        &self,
        doc: &DocumentAst,
        block_id: NodeId,
        mode: ViewMode,
    ) -> Option<(usize, usize)> {
        let span = self.ordered_span(doc)?;
        let b_idx = doc.index_of(block_id)?;
        if !is_block_visible_in_mode(&doc.blocks[b_idx], mode) {
            return None;
        }
        let len = block_plain_len(&doc.blocks[b_idx]);
        if span.start_idx == span.end_idx {
            if b_idx == span.start_idx {
                let s = span.start.offset.min(len);
                let e = span.end.offset.min(len);
                (s < e).then_some((s, e))
            } else {
                None
            }
        } else if b_idx < span.start_idx || b_idx > span.end_idx {
            None
        } else if b_idx == span.start_idx {
            (span.start.offset < len).then_some((span.start.offset, len))
        } else if b_idx == span.end_idx {
            (span.end.offset > 0).then_some((0, span.end.offset.min(len)))
        } else {
            (len > 0).then_some((0, len))
        }
    }

    /// Return ordered `(start, end)` byte range selected inside `block_id` (Document view).
    pub fn block_range(&self, doc: &DocumentAst, block_id: NodeId) -> Option<(usize, usize)> {
        self.block_range_in_view(doc, block_id, ViewMode::Document)
    }

    /// True if `block_id` is visible in `mode` and included in a multi-block selection span
    /// (useful for highlighting non-textual blocks such as `ThematicBreak`).
    pub fn is_block_in_span(&self, doc: &DocumentAst, block_id: NodeId, mode: ViewMode) -> bool {
        let Some(span) = self.ordered_span(doc) else {
            return false;
        };
        let Some(b_idx) = doc.index_of(block_id) else {
            return false;
        };
        if !is_block_visible_in_mode(&doc.blocks[b_idx], mode) {
            return false;
        }
        if span.start_idx == span.end_idx {
            false
        } else {
            b_idx >= span.start_idx && b_idx <= span.end_idx
        }
    }

    /// Clamp focus and anchor offsets to valid blocks and UTF-8 char boundaries.
    pub fn clamp(&mut self, doc: &DocumentAst) {
        if let Some(mut cur) = self.focus {
            if let Some(idx) = doc.index_of(cur.block_id) {
                if let Some(text) = block_plain_text(&doc.blocks[idx]) {
                    cur.offset = clamp_char_boundary(&text, cur.offset);
                    self.focus = Some(cur);
                } else if is_focusable_block(&doc.blocks[idx]) {
                    cur.offset = 0;
                    self.focus = Some(cur);
                } else {
                    self.focus =
                        doc.blocks
                            .iter()
                            .find(|b| is_focusable_block(b))
                            .map(|b| Cursor {
                                block_id: b.id(),
                                offset: 0,
                            });
                }
            } else {
                self.focus = doc
                    .blocks
                    .iter()
                    .find(|b| is_focusable_block(b))
                    .map(|b| Cursor {
                        block_id: b.id(),
                        offset: 0,
                    });
            }
        }
        if let Some(mut anchor) = self.anchor {
            if let Some(idx) = doc.index_of(anchor.block_id) {
                if let Some(text) = block_plain_text(&doc.blocks[idx]) {
                    anchor.offset = clamp_char_boundary(&text, anchor.offset);
                    self.anchor = Some(anchor);
                } else if is_focusable_block(&doc.blocks[idx]) {
                    anchor.offset = 0;
                    self.anchor = Some(anchor);
                } else {
                    self.anchor = None;
                }
            } else {
                self.anchor = None;
            }
        }
    }
}

pub(crate) fn is_focusable_block(block: &BlockNode) -> bool {
    matches!(
        block,
        BlockNode::Heading { .. }
            | BlockNode::Paragraph { .. }
            | BlockNode::Blockquote { .. }
            | BlockNode::List { .. }
            | BlockNode::Aside { .. }
            | BlockNode::Media { .. }
            | BlockNode::Calc { .. }
            | BlockNode::Table { .. }
            | BlockNode::StructuredList { .. }
            | BlockNode::ThematicBreak { .. }
    )
}

pub(crate) fn block_children_slice(block: &BlockNode) -> Option<&[InlineNode]> {
    match block {
        BlockNode::Heading { children, .. }
        | BlockNode::Paragraph { children, .. }
        | BlockNode::Blockquote { children, .. }
        | BlockNode::Aside { children, .. } => Some(children),
        BlockNode::List { .. }
        | BlockNode::Media { .. }
        | BlockNode::Calc { .. }
        | BlockNode::Table { .. }
        | BlockNode::StructuredList { .. }
        | BlockNode::PageBreak { .. }
        | BlockNode::ThematicBreak { .. } => None,
    }
}

pub(crate) fn block_children_mut(block: &mut BlockNode) -> Option<&mut Vec<InlineNode>> {
    match block {
        BlockNode::Heading { children, .. }
        | BlockNode::Paragraph { children, .. }
        | BlockNode::Blockquote { children, .. }
        | BlockNode::Aside { children, .. } => Some(children),
        BlockNode::List { .. }
        | BlockNode::Media { .. }
        | BlockNode::Calc { .. }
        | BlockNode::Table { .. }
        | BlockNode::StructuredList { .. }
        | BlockNode::PageBreak { .. }
        | BlockNode::ThematicBreak { .. } => None,
    }
}

pub(crate) fn list_item_ranges(items: &[Vec<InlineNode>]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::with_capacity(items.len());
    let mut cursor = 0usize;
    for (idx, item) in items.iter().enumerate() {
        let len = plain_inlines(item).len();
        ranges.push((cursor, cursor + len));
        cursor += len;
        if idx + 1 < items.len() {
            cursor += 1; // '\n' separator
        }
    }
    ranges
}

pub(crate) fn locate_list_item(items: &[Vec<InlineNode>], offset: usize) -> Option<(usize, usize)> {
    if items.is_empty() {
        return None;
    }
    let ranges = list_item_ranges(items);
    for (idx, &(start, end)) in ranges.iter().enumerate() {
        if offset <= end {
            return Some((idx, offset.saturating_sub(start)));
        }
    }
    let last_idx = items.len() - 1;
    let last_len = ranges[last_idx].1 - ranges[last_idx].0;
    Some((last_idx, last_len))
}

pub(crate) fn block_plain_text(block: &BlockNode) -> Option<String> {
    match block {
        BlockNode::Heading { children, .. }
        | BlockNode::Paragraph { children, .. }
        | BlockNode::Blockquote { children, .. }
        | BlockNode::Aside { children, .. } => Some(plain_inlines(children)),
        BlockNode::List { items, .. } => {
            let parts: Vec<String> = items.iter().map(|it| plain_inlines(it)).collect();
            Some(parts.join("\n"))
        }
        BlockNode::Media { alt, .. } => Some(alt.clone()),
        BlockNode::Calc { model, .. } => Some(model.title.clone()),
        BlockNode::Table { title, .. } => Some(title.clone().unwrap_or_else(|| "Table".into())),
        BlockNode::StructuredList { list, .. } => Some(list.title.clone()),
        BlockNode::PageBreak { .. } | BlockNode::ThematicBreak { .. } => None,
    }
}

pub(crate) fn block_plain_len(block: &BlockNode) -> usize {
    block_plain_text(block).map(|s| s.len()).unwrap_or(0)
}

pub(crate) fn clamp_char_boundary(s: &str, offset: usize) -> usize {
    let mut pos = offset.min(s.len());
    while pos > 0 && !s.is_char_boundary(pos) {
        pos -= 1;
    }
    pos
}
