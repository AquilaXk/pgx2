#![forbid(unsafe_code)]

use crate::rich::RgbaColor;
use crate::shape::{TextWrapMode, VerticalTextAlign};
use crate::TextAlignment;
use pgx2_contracts::{BudgetViolation, Q26Pt, RectQ26, SecurityBudget};
use pgx2_wire::{
    decode_reference, encode_reference, ArchiveObject, ObjectId, RawMessage, WireError,
};
use std::collections::BTreeMap;

/// Constant `MSG_LINKED_THREAD_ARCHIVE` (MSG LINKED THREAD ARCHIVE).
pub const MSG_LINKED_THREAD_ARCHIVE: u32 = 10_816;
/// Constant `MSG_CANVAS_PAGE_ARCHIVE` (MSG CANVAS PAGE ARCHIVE).
pub const MSG_CANVAS_PAGE_ARCHIVE: u32 = 10_817;

/// Enumerates `ThreadColorTag` variants for `linked_thread`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ThreadColorTag {
    Blue = 0,
    Green = 1,
    Orange = 2,
    Purple = 3,
    Red = 4,
    Teal = 5,
    Yellow = 6,
    Graphite = 7,
}

impl ThreadColorTag {
    /// Constructs `ThreadColorTag` via `from_u64`.
    pub const fn from_u64(v: u64) -> Self {
        match v & 7 {
            0 => ThreadColorTag::Blue,
            1 => ThreadColorTag::Green,
            2 => ThreadColorTag::Orange,
            3 => ThreadColorTag::Purple,
            4 => ThreadColorTag::Red,
            5 => ThreadColorTag::Teal,
            6 => ThreadColorTag::Yellow,
            _ => ThreadColorTag::Graphite,
        }
    }

    /// Executes `badge_rgba` on `ThreadColorTag`.
    pub const fn badge_rgba(self) -> RgbaColor {
        match self {
            ThreadColorTag::Blue => RgbaColor {
                r: 0,
                g: 122,
                b: 255,
                a: 255,
            },
            ThreadColorTag::Green => RgbaColor {
                r: 52,
                g: 199,
                b: 89,
                a: 255,
            },
            ThreadColorTag::Orange => RgbaColor {
                r: 255,
                g: 149,
                b: 0,
                a: 255,
            },
            ThreadColorTag::Purple => RgbaColor {
                r: 175,
                g: 82,
                b: 222,
                a: 255,
            },
            ThreadColorTag::Red => RgbaColor {
                r: 255,
                g: 59,
                b: 48,
                a: 255,
            },
            ThreadColorTag::Teal => RgbaColor {
                r: 48,
                g: 176,
                b: 199,
                a: 255,
            },
            ThreadColorTag::Yellow => RgbaColor {
                r: 235,
                g: 184,
                b: 0,
                a: 255,
            },
            ThreadColorTag::Graphite => RgbaColor {
                r: 110,
                g: 115,
                b: 123,
                a: 255,
            },
        }
    }

    /// Executes `short_name` on `ThreadColorTag`.
    pub const fn short_name(self) -> &'static str {
        match self {
            ThreadColorTag::Blue => "blue",
            ThreadColorTag::Green => "green",
            ThreadColorTag::Orange => "orange",
            ThreadColorTag::Purple => "purple",
            ThreadColorTag::Red => "red",
            ThreadColorTag::Teal => "teal",
            ThreadColorTag::Yellow => "yellow",
            ThreadColorTag::Graphite => "graphite",
        }
    }
}

/// Represents `FrameInsetPadding` (frame inset padding) in `linked_thread`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameInsetPadding {
    pub top_pt: f32,
    pub right_pt: f32,
    pub bottom_pt: f32,
    pub left_pt: f32,
}

impl Default for FrameInsetPadding {
    fn default() -> Self {
        Self::uniform(6.0)
    }
}

impl FrameInsetPadding {
    /// Executes `uniform` on `FrameInsetPadding`.
    pub const fn uniform(pt: f32) -> Self {
        Self {
            top_pt: pt,
            right_pt: pt,
            bottom_pt: pt,
            left_pt: pt,
        }
    }

    /// Executes `symmetric` on `FrameInsetPadding`.
    pub const fn symmetric(vertical_pt: f32, horizontal_pt: f32) -> Self {
        Self {
            top_pt: vertical_pt,
            right_pt: horizontal_pt,
            bottom_pt: vertical_pt,
            left_pt: horizontal_pt,
        }
    }

    /// Executes `inner_rect_q26` on `FrameInsetPadding`.
    pub fn inner_rect_q26(&self, outer: RectQ26) -> RectQ26 {
        let l = (outer.min_x + Q26Pt::from_pt_f32(self.left_pt.max(0.0))).min(outer.max_x);
        let t = (outer.min_y + Q26Pt::from_pt_f32(self.top_pt.max(0.0))).min(outer.max_y);
        let r = (outer.max_x - Q26Pt::from_pt_f32(self.right_pt.max(0.0))).max(l);
        let b = (outer.max_y - Q26Pt::from_pt_f32(self.bottom_pt.max(0.0))).max(t);
        RectQ26 {
            min_x: l,
            min_y: t,
            max_x: r,
            max_y: b,
        }
    }
}

/// Represents `FrameColumnSpec` (frame column spec) in `linked_thread`.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameColumnSpec {
    pub count: u8,
    pub gutter_pt: f32,
    pub equal_widths: bool,
    pub custom_ratios: Vec<f32>,
    pub balance_columns: bool,
    pub show_column_rule: bool,
}

impl Default for FrameColumnSpec {
    fn default() -> Self {
        Self {
            count: 1,
            gutter_pt: 12.0,
            equal_widths: true,
            custom_ratios: Vec::new(),
            balance_columns: false,
            show_column_rule: false,
        }
    }
}

impl FrameColumnSpec {
    /// Executes `equal` on `FrameColumnSpec`.
    pub fn equal(count: u8, gutter_pt: f32) -> Self {
        Self {
            count: count.clamp(1, 8),
            gutter_pt: gutter_pt.max(0.0),
            equal_widths: true,
            custom_ratios: Vec::new(),
            balance_columns: false,
            show_column_rule: false,
        }
    }

    /// Executes `resolve_subcolumn_rects_q26` on `FrameColumnSpec`.
    pub fn resolve_subcolumn_rects_q26(&self, inner: RectQ26) -> Vec<RectQ26> {
        let n = (self.count.clamp(1, 8)) as usize;
        if n == 1 {
            return vec![inner];
        }
        let total_w = inner.width().0.max(64);
        let gutter_q26 = Q26Pt::from_pt_f32(self.gutter_pt.max(0.0)).0;
        let all_gutters = gutter_q26.saturating_mul((n - 1) as i32);
        let usable_w = (total_w - all_gutters).max(n as i32 * 32);

        let mut widths = Vec::with_capacity(n);
        if self.equal_widths || self.custom_ratios.len() != n {
            let base = usable_w / (n as i32);
            let mut rem = usable_w - base * (n as i32);
            for _ in 0..n {
                let extra = if rem > 0 {
                    rem -= 1;
                    1
                } else {
                    0
                };
                widths.push(base + extra);
            }
        } else {
            let sum: f32 = self.custom_ratios.iter().map(|r| r.max(0.05)).sum();
            let mut acc = 0i32;
            for (idx, &ratio) in self.custom_ratios.iter().enumerate() {
                if idx + 1 == n {
                    widths.push((usable_w - acc).max(32));
                } else {
                    let w = ((usable_w as f32) * (ratio.max(0.05) / sum)).round() as i32;
                    let clamped = w.max(32);
                    widths.push(clamped);
                    acc += clamped;
                }
            }
        }

        let mut out = Vec::with_capacity(n);
        let mut cur_x = inner.min_x.0;
        for w in widths {
            let x0 = Q26Pt(cur_x);
            let x1 = Q26Pt((cur_x + w).min(inner.max_x.0));
            out.push(RectQ26 {
                min_x: x0,
                min_y: inner.min_y,
                max_x: x1,
                max_y: inner.max_y,
            });
            cur_x = cur_x.saturating_add(w).saturating_add(gutter_q26);
        }
        out
    }
}

/// Represents `ThreadParagraphStyle` (thread paragraph style) in `linked_thread`.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadParagraphStyle {
    pub utf16_start: u32,
    pub alignment: TextAlignment,
    pub font_family: String,
    pub font_size_pt: f32,
    pub bold: bool,
    pub italic: bool,
    pub color: RgbaColor,
    pub line_height_mult: f32,
    pub space_before_pt: f32,
    pub space_after_pt: f32,
    pub first_line_indent_pt: f32,
    pub left_indent_pt: f32,
    pub keep_with_next: bool,
    pub keep_lines_together: bool,
    pub heading_level: Option<u8>,
}

impl Default for ThreadParagraphStyle {
    fn default() -> Self {
        Self {
            utf16_start: 0,
            alignment: TextAlignment::Left,
            font_family: String::new(),
            font_size_pt: 10.5,
            bold: false,
            italic: false,
            color: RgbaColor::BLACK,
            line_height_mult: 1.32,
            space_before_pt: 0.0,
            space_after_pt: 4.5,
            first_line_indent_pt: 0.0,
            left_indent_pt: 0.0,
            keep_with_next: false,
            keep_lines_together: false,
            heading_level: None,
        }
    }
}

/// Represents `ThreadInlineLink` (thread inline link) in `linked_thread`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadInlineLink {
    pub utf16_start: u32,
    pub utf16_end: u32,
    pub url: String,
}

/// Represents `ThreadStoryParagraphView` (thread story paragraph view) in `linked_thread`.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadStoryParagraphView<'a> {
    pub paragraph_index: usize,
    pub utf16_start: u32,
    pub utf16_end: u32,
    pub text: &'a str,
    pub style: ThreadParagraphStyle,
}

/// Represents `ThreadStoryStorage` (thread story storage) in `linked_thread`.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadStoryStorage {
    pub storage_id: ObjectId,
    pub thread_id: u32,
    pub title: String,
    pub text: String,
    pub paragraph_styles: Vec<ThreadParagraphStyle>,
    pub hyperlinks: Vec<ThreadInlineLink>,
}

impl ThreadStoryStorage {
    /// Creates a new `ThreadStoryStorage` instance.
    pub fn new(storage_id: ObjectId, thread_id: u32, text: &str) -> Self {
        Self {
            storage_id,
            thread_id,
            title: format!("Story {}", thread_id),
            text: text.to_string(),
            paragraph_styles: vec![ThreadParagraphStyle::default()],
            hyperlinks: Vec::new(),
        }
    }

    /// Executes `utf16_len` on `ThreadStoryStorage`.
    pub fn utf16_len(&self) -> u32 {
        self.text.encode_utf16().count() as u32
    }

    /// Executes `style_at_utf16` on `ThreadStoryStorage`.
    pub fn style_at_utf16(&self, utf16_pos: u32) -> ThreadParagraphStyle {
        self.paragraph_styles
            .iter()
            .rev()
            .find(|s| s.utf16_start <= utf16_pos)
            .cloned()
            .unwrap_or_default()
    }

    /// Updates `ThreadStoryStorage` via `set_paragraph_style_at`.
    pub fn set_paragraph_style_at(&mut self, utf16_start: u32, mut style: ThreadParagraphStyle) {
        let next_para_u16 = {
            let mut cur_u16 = 0u32;
            let mut found = None;
            for ch in self.text.chars() {
                let next = cur_u16 + (ch.len_utf16() as u32);
                if ch == '\n' && cur_u16 >= utf16_start {
                    found = Some(next);
                    break;
                }
                cur_u16 = next;
            }
            found
        };
        if let Some(next_start) = next_para_u16 {
            let has_explicit_next = self
                .paragraph_styles
                .iter()
                .any(|s| s.utf16_start == next_start);
            if !has_explicit_next {
                let mut preserved = self.style_at_utf16(next_start);
                preserved.utf16_start = next_start;
                self.paragraph_styles.push(preserved);
            }
        }
        style.utf16_start = utf16_start;
        if let Some(pos) = self
            .paragraph_styles
            .iter()
            .position(|s| s.utf16_start == utf16_start)
        {
            self.paragraph_styles[pos] = style;
        } else {
            self.paragraph_styles.push(style);
        }
        self.paragraph_styles.sort_by_key(|s| s.utf16_start);
    }

    /// Executes `paragraphs` on `ThreadStoryStorage`.
    pub fn paragraphs(&self) -> Vec<ThreadStoryParagraphView<'_>> {
        let mut out = Vec::new();
        let mut byte_start = 0usize;
        let mut u16_start = 0u32;
        let mut cur_u16 = 0u32;
        let mut p_idx = 0usize;

        for (b_idx, ch) in self.text.char_indices() {
            if ch == '\n' {
                let slice = &self.text[byte_start..b_idx];
                let st = self.style_at_utf16(u16_start);
                out.push(ThreadStoryParagraphView {
                    paragraph_index: p_idx,
                    utf16_start: u16_start,
                    utf16_end: cur_u16,
                    text: slice,
                    style: st,
                });
                p_idx += 1;
                cur_u16 += 1;
                u16_start = cur_u16;
                byte_start = b_idx + 1;
            } else {
                cur_u16 += ch.len_utf16() as u32;
            }
        }

        let tail = &self.text[byte_start..];
        let st = self.style_at_utf16(u16_start);
        out.push(ThreadStoryParagraphView {
            paragraph_index: p_idx,
            utf16_start: u16_start,
            utf16_end: cur_u16,
            text: tail,
            style: st,
        });
        out
    }

    /// Executes `utf16_to_byte_offset` on `ThreadStoryStorage`.
    pub fn utf16_to_byte_offset(&self, target_u16: u32) -> usize {
        if target_u16 == 0 {
            return 0;
        }
        let mut acc = 0u32;
        for (b_idx, ch) in self.text.char_indices() {
            if acc >= target_u16 {
                return b_idx;
            }
            acc += ch.len_utf16() as u32;
        }
        self.text.len()
    }

    /// Executes `replace_utf16_range` on `ThreadStoryStorage`.
    pub fn replace_utf16_range(&mut self, start_u16: u32, end_u16: u32, replacement: &str) {
        let total = self.utf16_len();
        let s = start_u16.min(total);
        let e = end_u16.max(s).min(total);
        let sb = self.utf16_to_byte_offset(s);
        let eb = self.utf16_to_byte_offset(e);
        let ins_u16 = replacement.encode_utf16().count() as i64;
        let del_u16 = (e - s) as i64;
        let delta = ins_u16 - del_u16;

        self.text.replace_range(sb..eb, replacement);

        for st in &mut self.paragraph_styles {
            if st.utf16_start > e {
                st.utf16_start = ((st.utf16_start as i64) + delta).max(0) as u32;
            } else if st.utf16_start > s {
                st.utf16_start = s;
            }
        }
        self.paragraph_styles.sort_by_key(|x| x.utf16_start);
        self.paragraph_styles.dedup_by_key(|x| x.utf16_start);

        let mut kept_links = Vec::with_capacity(self.hyperlinks.len());
        for mut lnk in self.hyperlinks.drain(..) {
            if lnk.utf16_end <= s {
                kept_links.push(lnk);
            } else if lnk.utf16_start >= e {
                lnk.utf16_start = ((lnk.utf16_start as i64) + delta).max(0) as u32;
                lnk.utf16_end = ((lnk.utf16_end as i64) + delta).max(lnk.utf16_start as i64) as u32;
                kept_links.push(lnk);
            } else {
                let new_end = ((lnk.utf16_end as i64) + delta).max(lnk.utf16_start as i64) as u32;
                if new_end > lnk.utf16_start {
                    lnk.utf16_end = new_end;
                    kept_links.push(lnk);
                }
            }
        }
        self.hyperlinks = kept_links;
    }
}

/// Represents `LinkedTextFrame` (linked text frame) in `linked_thread`.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkedTextFrame {
    pub frame_id: ObjectId,
    pub thread_id: u32,
    pub order_in_thread: u32,
    pub color_tag: ThreadColorTag,
    pub name: String,
    pub page_index: u32,
    pub x_pt: f32,
    pub y_pt: f32,
    pub width_pt: f32,
    pub height_pt: f32,
    pub rotation_deg: f32,
    pub padding: FrameInsetPadding,
    pub columns: FrameColumnSpec,
    pub wrap_mode: TextWrapMode,
    pub wrap_margin_pt: f32,
    pub vertical_align: VerticalTextAlign,
    pub fill_rgba: Option<RgbaColor>,
    pub stroke_rgba: Option<RgbaColor>,
    pub stroke_width_pt: f32,
    pub corner_radius_pt: f32,
    pub locked: bool,
}

impl LinkedTextFrame {
    /// Executes `new_box` on `LinkedTextFrame`.
    #[allow(clippy::too_many_arguments)]
    pub fn new_box(
        frame_id: ObjectId,
        thread_id: u32,
        order_in_thread: u32,
        color_tag: ThreadColorTag,
        page_index: u32,
        x_pt: f32,
        y_pt: f32,
        width_pt: f32,
        height_pt: f32,
    ) -> Self {
        Self {
            frame_id,
            thread_id,
            order_in_thread,
            color_tag,
            name: format!("Thread {} Frame {}", thread_id, order_in_thread + 1),
            page_index,
            x_pt,
            y_pt,
            width_pt: width_pt.max(24.0),
            height_pt: height_pt.max(18.0),
            rotation_deg: 0.0,
            padding: FrameInsetPadding::default(),
            columns: FrameColumnSpec::default(),
            wrap_mode: TextWrapMode::AroundBoundingBox { margin_pt: 8.0 },
            wrap_margin_pt: 8.0,
            vertical_align: VerticalTextAlign::Top,
            fill_rgba: Some(RgbaColor {
                r: 252,
                g: 253,
                b: 255,
                a: 255,
            }),
            stroke_rgba: Some(RgbaColor {
                r: 196,
                g: 205,
                b: 218,
                a: 255,
            }),
            stroke_width_pt: 0.75,
            corner_radius_pt: 3.0,
            locked: false,
        }
    }

    /// Executes `outer_rect_q26` on `LinkedTextFrame`.
    pub fn outer_rect_q26(&self) -> RectQ26 {
        RectQ26::from_pt_xywh(self.x_pt, self.y_pt, self.width_pt, self.height_pt)
    }

    /// Executes `inner_content_rect_q26` on `LinkedTextFrame`.
    pub fn inner_content_rect_q26(&self) -> RectQ26 {
        self.padding.inner_rect_q26(self.outer_rect_q26())
    }

    /// Executes `subcolumn_rects_q26` on `LinkedTextFrame`.
    pub fn subcolumn_rects_q26(&self) -> Vec<RectQ26> {
        self.columns
            .resolve_subcolumn_rects_q26(self.inner_content_rect_q26())
    }
}

/// Represents `CanvasPageSpec` (canvas page spec) in `linked_thread`.
#[derive(Debug, Clone, PartialEq)]
pub struct CanvasPageSpec {
    pub page_index: u32,
    pub section_id: ObjectId,
    pub master_id: Option<ObjectId>,
    pub label: String,
    pub custom_width_pt: Option<f32>,
    pub custom_height_pt: Option<f32>,
    pub background_rgba: Option<RgbaColor>,
    pub suppress_master_objects: bool,
}

impl CanvasPageSpec {
    /// Executes `standard` on `CanvasPageSpec`.
    pub fn standard(page_index: u32, section_id: ObjectId) -> Self {
        Self {
            page_index,
            section_id,
            master_id: None,
            label: format!("Canvas {}", page_index + 1),
            custom_width_pt: None,
            custom_height_pt: None,
            background_rgba: None,
            suppress_master_objects: false,
        }
    }
}

/// Represents `LinkedTextThreadGraph` (linked text thread graph) in `linked_thread`.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkedTextThreadGraph {
    pub archive_id: ObjectId,
    pub stories: BTreeMap<u32, ThreadStoryStorage>,
    pub frames: Vec<LinkedTextFrame>,
    pub canvas_pages: Vec<CanvasPageSpec>,
    pub next_thread_id: u32,
}

impl Default for LinkedTextThreadGraph {
    fn default() -> Self {
        Self::new(ObjectId(0))
    }
}

impl LinkedTextThreadGraph {
    /// Creates a new `LinkedTextThreadGraph` instance.
    pub fn new(archive_id: ObjectId) -> Self {
        Self {
            archive_id,
            stories: BTreeMap::new(),
            frames: Vec::new(),
            canvas_pages: Vec::new(),
            next_thread_id: 1,
        }
    }

    /// Returns whether `LinkedTextThreadGraph` satisfies `is_empty`.
    pub fn is_empty(&self) -> bool {
        self.stories.is_empty() && self.frames.is_empty() && self.canvas_pages.is_empty()
    }

    /// Executes `allocate_thread_id` on `LinkedTextThreadGraph`.
    pub fn allocate_thread_id(&mut self) -> u32 {
        let used_max = self.stories.keys().copied().max().unwrap_or(0);
        if self.next_thread_id <= used_max {
            self.next_thread_id = used_max + 1;
        }
        let id = self.next_thread_id.max(1);
        self.next_thread_id = id + 1;
        id
    }

    /// Executes `create_thread` on `LinkedTextThreadGraph`.
    pub fn create_thread(
        &mut self,
        storage_id: ObjectId,
        color_tag: ThreadColorTag,
        initial_text: &str,
        mut initial_frames: Vec<LinkedTextFrame>,
    ) -> u32 {
        let tid = self.allocate_thread_id();
        let story = ThreadStoryStorage::new(storage_id, tid, initial_text);
        self.stories.insert(tid, story);
        for (idx, frame) in initial_frames.iter_mut().enumerate() {
            frame.thread_id = tid;
            frame.order_in_thread = idx as u32;
            frame.color_tag = color_tag;
            self.frames.push(frame.clone());
        }
        self.renormalize_thread_orders(tid);
        tid
    }

    /// Executes `append_frame_to_thread` on `LinkedTextThreadGraph`.
    pub fn append_frame_to_thread(&mut self, thread_id: u32, mut frame: LinkedTextFrame) -> bool {
        if !self.stories.contains_key(&thread_id) {
            return false;
        }
        let next_order = self
            .frames
            .iter()
            .filter(|f| f.thread_id == thread_id)
            .count() as u32;
        let color = self
            .frames
            .iter()
            .find(|f| f.thread_id == thread_id)
            .map(|f| f.color_tag)
            .unwrap_or(frame.color_tag);
        frame.thread_id = thread_id;
        frame.order_in_thread = next_order;
        frame.color_tag = color;
        self.frames.push(frame);
        self.renormalize_thread_orders(thread_id);
        true
    }

    /// Executes `ordered_frames_for_thread` on `LinkedTextThreadGraph`.
    pub fn ordered_frames_for_thread(&self, thread_id: u32) -> Vec<&LinkedTextFrame> {
        let mut list: Vec<&LinkedTextFrame> = self
            .frames
            .iter()
            .filter(|f| f.thread_id == thread_id)
            .collect();
        list.sort_by_key(|f| (f.order_in_thread, f.frame_id.0));
        list
    }

    /// Executes `frames_on_page` on `LinkedTextThreadGraph`.
    pub fn frames_on_page(&self, page_index: u32) -> Vec<&LinkedTextFrame> {
        self.frames
            .iter()
            .filter(|f| f.page_index == page_index)
            .collect()
    }

    /// Executes `max_referenced_page_index` on `LinkedTextThreadGraph`.
    pub fn max_referenced_page_index(&self) -> Option<u32> {
        let max_frame = self.frames.iter().map(|f| f.page_index).max();
        let max_canvas = self.canvas_pages.iter().map(|p| p.page_index).max();
        match (max_frame, max_canvas) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    /// Executes `renormalize_thread_orders` on `LinkedTextThreadGraph`.
    pub fn renormalize_thread_orders(&mut self, thread_id: u32) {
        let mut indices: Vec<usize> = self
            .frames
            .iter()
            .enumerate()
            .filter_map(|(i, f)| (f.thread_id == thread_id).then_some(i))
            .collect();
        indices.sort_by_key(|&i| (self.frames[i].order_in_thread, self.frames[i].frame_id.0));
        for (new_ord, idx) in indices.into_iter().enumerate() {
            self.frames[idx].order_in_thread = new_ord as u32;
        }
    }

    /// Executes `remove_frame_and_reflow` on `LinkedTextThreadGraph`.
    pub fn remove_frame_and_reflow(&mut self, frame_id: ObjectId) -> bool {
        let tid_opt = self
            .frames
            .iter()
            .find(|f| f.frame_id == frame_id)
            .map(|f| f.thread_id);
        let Some(tid) = tid_opt else {
            return false;
        };
        self.frames.retain(|f| f.frame_id != frame_id);
        if self.frames.iter().any(|f| f.thread_id == tid) {
            self.renormalize_thread_orders(tid);
        } else {
            self.stories.remove(&tid);
        }
        true
    }

    /// Executes `reorder_frame_in_thread` on `LinkedTextThreadGraph`.
    pub fn reorder_frame_in_thread(
        &mut self,
        frame_id: ObjectId,
        new_zero_based_order: u32,
    ) -> bool {
        let Some(pos) = self.frames.iter().position(|f| f.frame_id == frame_id) else {
            return false;
        };
        let tid = self.frames[pos].thread_id;
        let mut thread_frame_ids: Vec<ObjectId> = self
            .ordered_frames_for_thread(tid)
            .into_iter()
            .map(|f| f.frame_id)
            .collect();
        thread_frame_ids.retain(|&id| id != frame_id);
        let ins = (new_zero_based_order as usize).min(thread_frame_ids.len());
        thread_frame_ids.insert(ins, frame_id);

        for (ord, fid) in thread_frame_ids.into_iter().enumerate() {
            if let Some(f) = self.frames.iter_mut().find(|x| x.frame_id == fid) {
                f.order_in_thread = ord as u32;
            }
        }
        true
    }

    /// Executes `unlink_frame_into_standalone` on `LinkedTextThreadGraph`.
    pub fn unlink_frame_into_standalone(
        &mut self,
        frame_id: ObjectId,
        new_storage_id: ObjectId,
        new_color: ThreadColorTag,
        extracted_text: &str,
    ) -> Option<u32> {
        let pos = self.frames.iter().position(|f| f.frame_id == frame_id)?;
        let old_tid = self.frames[pos].thread_id;
        let new_tid = self.allocate_thread_id();
        self.stories.insert(
            new_tid,
            ThreadStoryStorage::new(new_storage_id, new_tid, extracted_text),
        );
        self.frames[pos].thread_id = new_tid;
        self.frames[pos].order_in_thread = 0;
        self.frames[pos].color_tag = new_color;
        self.renormalize_thread_orders(old_tid);
        Some(new_tid)
    }

    /// Executes `merge_threads` on `LinkedTextThreadGraph`.
    pub fn merge_threads(&mut self, target_thread_id: u32, source_thread_id: u32) -> bool {
        if target_thread_id == source_thread_id
            || !self.stories.contains_key(&target_thread_id)
            || !self.stories.contains_key(&source_thread_id)
        {
            return false;
        }
        let Some(src_story) = self.stories.remove(&source_thread_id) else {
            return false;
        };
        let target_color = self
            .frames
            .iter()
            .find(|f| f.thread_id == target_thread_id)
            .map(|f| f.color_tag)
            .unwrap_or(ThreadColorTag::Blue);

        if let Some(dst_story) = self.stories.get_mut(&target_thread_id) {
            if !src_story.text.is_empty() {
                if !dst_story.text.is_empty() && !dst_story.text.ends_with('\n') {
                    dst_story.text.push('\n');
                }
                let base_u16 = dst_story.utf16_len();
                dst_story.text.push_str(&src_story.text);
                for mut pst in src_story.paragraph_styles {
                    pst.utf16_start += base_u16;
                    dst_story.paragraph_styles.push(pst);
                }
                for mut lnk in src_story.hyperlinks {
                    lnk.utf16_start += base_u16;
                    lnk.utf16_end += base_u16;
                    dst_story.hyperlinks.push(lnk);
                }
            }
        }

        let base_order = self
            .frames
            .iter()
            .filter(|f| f.thread_id == target_thread_id)
            .count() as u32;
        let mut src_indices: Vec<usize> = self
            .frames
            .iter()
            .enumerate()
            .filter_map(|(i, f)| (f.thread_id == source_thread_id).then_some(i))
            .collect();
        src_indices.sort_by_key(|&i| self.frames[i].order_in_thread);

        for (offset, idx) in src_indices.into_iter().enumerate() {
            self.frames[idx].thread_id = target_thread_id;
            self.frames[idx].order_in_thread = base_order + (offset as u32);
            self.frames[idx].color_tag = target_color;
        }
        self.renormalize_thread_orders(target_thread_id);
        true
    }

    /// Executes `insert_canvas_page` on `LinkedTextThreadGraph`.
    pub fn insert_canvas_page(&mut self, at_index: u32, section_id: ObjectId) {
        for p in &mut self.canvas_pages {
            if p.page_index >= at_index {
                p.page_index += 1;
            }
        }
        for f in &mut self.frames {
            if f.page_index >= at_index {
                f.page_index += 1;
            }
        }
        self.canvas_pages
            .push(CanvasPageSpec::standard(at_index, section_id));
        self.canvas_pages.sort_by_key(|p| p.page_index);
    }

    /// Executes `delete_canvas_page` on `LinkedTextThreadGraph`.
    pub fn delete_canvas_page(&mut self, page_index: u32) -> bool {
        let before = self.canvas_pages.len();
        self.canvas_pages.retain(|p| p.page_index != page_index);
        if self.canvas_pages.len() == before {
            return false;
        }
        let orphaned_ids: Vec<ObjectId> = self
            .frames
            .iter()
            .filter(|f| f.page_index == page_index)
            .map(|f| f.frame_id)
            .collect();
        for fid in orphaned_ids {
            self.remove_frame_and_reflow(fid);
        }
        for p in &mut self.canvas_pages {
            if p.page_index > page_index {
                p.page_index -= 1;
            }
        }
        for f in &mut self.frames {
            if f.page_index > page_index {
                f.page_index -= 1;
            }
        }
        true
    }

    /// Executes `validate_budget` on `LinkedTextThreadGraph`.
    pub fn validate_budget(&self, budget: &SecurityBudget) -> Result<(), BudgetViolation> {
        budget.check_linked_frame_hops(self.frames.len())?;
        for &tid in self.stories.keys() {
            let chain = self.ordered_frames_for_thread(tid);
            budget.check_linked_frame_hops(chain.len())?;
            let mut seen_words = [0u64; 16];
            for frame in chain {
                let slot = (frame.frame_id.0 as usize) & 1023;
                let w = slot >> 6;
                let b = slot & 63;
                let mask = 1u64 << b;
                if (seen_words[w] & mask) != 0
                    && self
                        .frames
                        .iter()
                        .filter(|x| x.frame_id == frame.frame_id)
                        .count()
                        > 1
                {
                    return Err(BudgetViolation::LinkedFrameHopsExceeded {
                        actual: budget.max_linked_frame_hops + 1,
                        limit: budget.max_linked_frame_hops,
                    });
                }
                seen_words[w] |= mask;
            }
        }
        Ok(())
    }
}

fn encode_para_style_msg(st: &ThreadParagraphStyle) -> Vec<u8> {
    let mut m = RawMessage::default();
    m.set_varint(1, st.utf16_start as u64);
    m.set_varint(2, st.alignment as u64);
    if !st.font_family.is_empty() {
        m.set_str(3, &st.font_family);
    }
    m.set_f32(4, st.font_size_pt);
    if st.bold {
        m.set_bool(5, true);
    }
    if st.italic {
        m.set_bool(6, true);
    }
    m.set_bytes(7, st.color.to_tsp_color_bytes());
    m.set_f32(8, st.line_height_mult);
    if st.space_before_pt != 0.0 {
        m.set_f32(9, st.space_before_pt);
    }
    m.set_f32(10, st.space_after_pt);
    if st.first_line_indent_pt != 0.0 {
        m.set_f32(11, st.first_line_indent_pt);
    }
    if st.left_indent_pt != 0.0 {
        m.set_f32(12, st.left_indent_pt);
    }
    if st.keep_with_next {
        m.set_bool(13, true);
    }
    if st.keep_lines_together {
        m.set_bool(14, true);
    }
    if let Some(hl) = st.heading_level {
        m.set_varint(15, hl as u64);
    }
    m.encode()
}

fn decode_para_style_msg(bytes: &[u8]) -> Result<ThreadParagraphStyle, WireError> {
    let m = RawMessage::decode(bytes)?;
    let def = ThreadParagraphStyle::default();
    Ok(ThreadParagraphStyle {
        utf16_start: m.get_varint(1).unwrap_or(0) as u32,
        alignment: TextAlignment::from_u64(m.get_varint(2).unwrap_or(0)),
        font_family: m.get_str(3)?.unwrap_or("").to_string(),
        font_size_pt: m.get_f32(4).unwrap_or(def.font_size_pt),
        bold: m.get_bool(5).unwrap_or(false),
        italic: m.get_bool(6).unwrap_or(false),
        color: m
            .get_bytes(7)
            .and_then(|b| RgbaColor::from_tsp_color_bytes(b).ok())
            .unwrap_or(def.color),
        line_height_mult: m.get_f32(8).unwrap_or(def.line_height_mult),
        space_before_pt: m.get_f32(9).unwrap_or(0.0),
        space_after_pt: m.get_f32(10).unwrap_or(def.space_after_pt),
        first_line_indent_pt: m.get_f32(11).unwrap_or(0.0),
        left_indent_pt: m.get_f32(12).unwrap_or(0.0),
        keep_with_next: m.get_bool(13).unwrap_or(false),
        keep_lines_together: m.get_bool(14).unwrap_or(false),
        heading_level: m.get_varint(15).map(|v| (v as u8).clamp(1, 6)),
    })
}

fn encode_story_msg(story: &ThreadStoryStorage) -> Vec<u8> {
    let mut m = RawMessage::default();
    m.set_bytes(1, encode_reference(story.storage_id));
    m.set_varint(2, story.thread_id as u64);
    if !story.title.is_empty() {
        m.set_str(3, &story.title);
    }
    if !story.text.is_empty() {
        m.set_str(4, &story.text);
    }
    let styles: Vec<Vec<u8>> = story
        .paragraph_styles
        .iter()
        .map(encode_para_style_msg)
        .collect();
    if !styles.is_empty() {
        m.replace_repeated_bytes(5, styles);
    }
    let links: Vec<Vec<u8>> = story
        .hyperlinks
        .iter()
        .map(|l| {
            let mut lm = RawMessage::default();
            lm.set_varint(1, l.utf16_start as u64);
            lm.set_varint(2, l.utf16_end as u64);
            lm.set_str(3, &l.url);
            lm.encode()
        })
        .collect();
    if !links.is_empty() {
        m.replace_repeated_bytes(6, links);
    }
    m.encode()
}

fn decode_story_msg(bytes: &[u8]) -> Result<ThreadStoryStorage, WireError> {
    let m = RawMessage::decode(bytes)?;
    let storage_id = m
        .get_bytes(1)
        .and_then(|b| decode_reference(b).ok())
        .unwrap_or(ObjectId(500));
    let thread_id = m.get_varint(2).unwrap_or(1) as u32;
    let title = m.get_str(3)?.unwrap_or("").to_string();
    let text = m.get_str(4)?.unwrap_or("").to_string();
    let mut paragraph_styles = Vec::new();
    for sb in m.get_all_bytes(5) {
        paragraph_styles.push(decode_para_style_msg(sb)?);
    }
    if paragraph_styles.is_empty() {
        paragraph_styles.push(ThreadParagraphStyle::default());
    }
    let mut hyperlinks = Vec::new();
    for lb in m.get_all_bytes(6) {
        let lm = RawMessage::decode(lb)?;
        hyperlinks.push(ThreadInlineLink {
            utf16_start: lm.get_varint(1).unwrap_or(0) as u32,
            utf16_end: lm.get_varint(2).unwrap_or(0) as u32,
            url: lm.get_str(3)?.unwrap_or("").to_string(),
        });
    }
    Ok(ThreadStoryStorage {
        storage_id,
        thread_id,
        title,
        text,
        paragraph_styles,
        hyperlinks,
    })
}

fn encode_frame_msg(frame: &LinkedTextFrame) -> Vec<u8> {
    let mut m = RawMessage::default();
    m.set_bytes(1, encode_reference(frame.frame_id));
    m.set_varint(2, frame.thread_id as u64);
    m.set_varint(3, frame.order_in_thread as u64);
    m.set_varint(4, frame.color_tag as u64);
    if !frame.name.is_empty() {
        m.set_str(5, &frame.name);
    }
    m.set_varint(6, frame.page_index as u64);
    m.set_f32(7, frame.x_pt);
    m.set_f32(8, frame.y_pt);
    m.set_f32(9, frame.width_pt);
    m.set_f32(10, frame.height_pt);
    if frame.rotation_deg != 0.0 {
        m.set_f32(11, frame.rotation_deg);
    }

    let mut pad = RawMessage::default();
    pad.set_f32(1, frame.padding.top_pt);
    pad.set_f32(2, frame.padding.right_pt);
    pad.set_f32(3, frame.padding.bottom_pt);
    pad.set_f32(4, frame.padding.left_pt);
    m.set_bytes(12, pad.encode());

    let mut col = RawMessage::default();
    col.set_varint(1, frame.columns.count as u64);
    col.set_f32(2, frame.columns.gutter_pt);
    col.set_bool(3, frame.columns.equal_widths);
    col.set_bool(4, frame.columns.balance_columns);
    col.set_bool(5, frame.columns.show_column_rule);
    if !frame.columns.custom_ratios.is_empty() {
        let ratios: Vec<Vec<u8>> = frame
            .columns
            .custom_ratios
            .iter()
            .map(|&r| {
                let mut rm = RawMessage::default();
                rm.set_f32(1, r);
                rm.encode()
            })
            .collect();
        col.replace_repeated_bytes(6, ratios);
    }
    m.set_bytes(13, col.encode());

    m.set_bytes(14, frame.wrap_mode.encode_exterior_wrap());
    m.set_f32(15, frame.wrap_margin_pt);
    m.set_varint(16, frame.vertical_align as u64);
    if let Some(fill) = frame.fill_rgba {
        m.set_bytes(17, fill.to_tsp_color_bytes());
    }
    if let Some(stroke) = frame.stroke_rgba {
        m.set_bytes(18, stroke.to_tsp_color_bytes());
    }
    m.set_f32(19, frame.stroke_width_pt);
    m.set_f32(20, frame.corner_radius_pt);
    if frame.locked {
        m.set_bool(21, true);
    }
    m.encode()
}

fn decode_frame_msg(bytes: &[u8]) -> Result<LinkedTextFrame, WireError> {
    let m = RawMessage::decode(bytes)?;
    let frame_id = m
        .get_bytes(1)
        .and_then(|b| decode_reference(b).ok())
        .unwrap_or(ObjectId(600));
    let thread_id = m.get_varint(2).unwrap_or(1) as u32;
    let order_in_thread = m.get_varint(3).unwrap_or(0) as u32;
    let color_tag = ThreadColorTag::from_u64(m.get_varint(4).unwrap_or(0));
    let name = m.get_str(5)?.unwrap_or("").to_string();
    let page_index = m.get_varint(6).unwrap_or(0) as u32;
    let x_pt = m.get_f32(7).unwrap_or(56.0);
    let y_pt = m.get_f32(8).unwrap_or(56.0);
    let width_pt = m.get_f32(9).unwrap_or(200.0);
    let height_pt = m.get_f32(10).unwrap_or(120.0);
    let rotation_deg = m.get_f32(11).unwrap_or(0.0);

    let padding = match m.get_bytes(12) {
        Some(pb) => {
            let pm = RawMessage::decode(pb)?;
            FrameInsetPadding {
                top_pt: pm.get_f32(1).unwrap_or(6.0),
                right_pt: pm.get_f32(2).unwrap_or(6.0),
                bottom_pt: pm.get_f32(3).unwrap_or(6.0),
                left_pt: pm.get_f32(4).unwrap_or(6.0),
            }
        }
        None => FrameInsetPadding::default(),
    };

    let columns = match m.get_bytes(13) {
        Some(cb) => {
            let cm = RawMessage::decode(cb)?;
            let mut custom_ratios = Vec::new();
            for rb in cm.get_all_bytes(6) {
                let rm = RawMessage::decode(rb)?;
                if let Some(r) = rm.get_f32(1) {
                    custom_ratios.push(r);
                }
            }
            FrameColumnSpec {
                count: (cm.get_varint(1).unwrap_or(1) as u8).clamp(1, 8),
                gutter_pt: cm.get_f32(2).unwrap_or(12.0),
                equal_widths: cm.get_bool(3).unwrap_or(true),
                custom_ratios,
                balance_columns: cm.get_bool(4).unwrap_or(false),
                show_column_rule: cm.get_bool(5).unwrap_or(false),
            }
        }
        None => FrameColumnSpec::default(),
    };

    let wrap_margin_pt = m.get_f32(15).unwrap_or(8.0);
    let wrap_mode = match m.get_bytes(14) {
        Some(wb) => TextWrapMode::decode_exterior_wrap(wb)?,
        None => TextWrapMode::AroundBoundingBox {
            margin_pt: wrap_margin_pt,
        },
    };
    let vertical_align = match m.get_varint(16).unwrap_or(0) {
        1 => VerticalTextAlign::Middle,
        2 => VerticalTextAlign::Bottom,
        _ => VerticalTextAlign::Top,
    };

    Ok(LinkedTextFrame {
        frame_id,
        thread_id,
        order_in_thread,
        color_tag,
        name,
        page_index,
        x_pt,
        y_pt,
        width_pt,
        height_pt,
        rotation_deg,
        padding,
        columns,
        wrap_mode,
        wrap_margin_pt: m.get_f32(15).unwrap_or(8.0),
        vertical_align,
        fill_rgba: m
            .get_bytes(17)
            .and_then(|b| RgbaColor::from_tsp_color_bytes(b).ok()),
        stroke_rgba: m
            .get_bytes(18)
            .and_then(|b| RgbaColor::from_tsp_color_bytes(b).ok()),
        stroke_width_pt: m.get_f32(19).unwrap_or(0.75),
        corner_radius_pt: m.get_f32(20).unwrap_or(3.0),
        locked: m.get_bool(21).unwrap_or(false),
    })
}

fn encode_canvas_page_msg(page: &CanvasPageSpec) -> Vec<u8> {
    let mut m = RawMessage::default();
    m.set_varint(1, page.page_index as u64);
    m.set_bytes(2, encode_reference(page.section_id));
    if let Some(mid) = page.master_id {
        m.set_bytes(3, encode_reference(mid));
    }
    if !page.label.is_empty() {
        m.set_str(4, &page.label);
    }
    if let Some(w) = page.custom_width_pt {
        m.set_f32(5, w);
    }
    if let Some(h) = page.custom_height_pt {
        m.set_f32(6, h);
    }
    if let Some(bg) = page.background_rgba {
        m.set_bytes(7, bg.to_tsp_color_bytes());
    }
    if page.suppress_master_objects {
        m.set_bool(8, true);
    }
    m.encode()
}

fn decode_canvas_page_msg(bytes: &[u8]) -> Result<CanvasPageSpec, WireError> {
    let m = RawMessage::decode(bytes)?;
    Ok(CanvasPageSpec {
        page_index: m.get_varint(1).unwrap_or(0) as u32,
        section_id: m
            .get_bytes(2)
            .and_then(|b| decode_reference(b).ok())
            .unwrap_or(ObjectId(4)),
        master_id: m.get_bytes(3).and_then(|b| decode_reference(b).ok()),
        label: m.get_str(4)?.unwrap_or("").to_string(),
        custom_width_pt: m.get_f32(5),
        custom_height_pt: m.get_f32(6),
        background_rgba: m
            .get_bytes(7)
            .and_then(|b| RgbaColor::from_tsp_color_bytes(b).ok()),
        suppress_master_objects: m.get_bool(8).unwrap_or(false),
    })
}

/// Computes or performs `encode_linked_thread_graph_object` in `linked_thread`.
pub fn encode_linked_thread_graph_object(graph: &LinkedTextThreadGraph) -> ArchiveObject {
    let mut m = RawMessage::default();
    let stories: Vec<Vec<u8>> = graph.stories.values().map(encode_story_msg).collect();
    if !stories.is_empty() {
        m.replace_repeated_bytes(1, stories);
    }
    let frames: Vec<Vec<u8>> = graph.frames.iter().map(encode_frame_msg).collect();
    if !frames.is_empty() {
        m.replace_repeated_bytes(2, frames);
    }
    let pages: Vec<Vec<u8>> = graph
        .canvas_pages
        .iter()
        .map(encode_canvas_page_msg)
        .collect();
    if !pages.is_empty() {
        m.replace_repeated_bytes(3, pages);
    }
    m.set_varint(4, graph.next_thread_id as u64);

    let archive_id = if graph.archive_id.0 == 0 {
        ObjectId(16)
    } else {
        graph.archive_id
    };
    ArchiveObject::new_single(archive_id, MSG_LINKED_THREAD_ARCHIVE, vec![1, 0, 5], m)
}

/// Computes or performs `decode_linked_thread_graph_object` in `linked_thread`.
pub fn decode_linked_thread_graph_object(
    obj: &ArchiveObject,
) -> Result<Option<LinkedTextThreadGraph>, WireError> {
    if obj.primary_type() != Some(MSG_LINKED_THREAD_ARCHIVE) {
        return Ok(None);
    }
    let Some(m) = obj.primary_message() else {
        return Ok(None);
    };
    let mut stories = BTreeMap::new();
    for sb in m.get_all_bytes(1) {
        let st = decode_story_msg(sb)?;
        stories.insert(st.thread_id, st);
    }
    let mut frames = Vec::new();
    for fb in m.get_all_bytes(2) {
        frames.push(decode_frame_msg(fb)?);
    }
    let mut canvas_pages = Vec::new();
    for pb in m.get_all_bytes(3) {
        canvas_pages.push(decode_canvas_page_msg(pb)?);
    }
    canvas_pages.sort_by_key(|p| p.page_index);
    let max_tid = stories.keys().copied().max().unwrap_or(0);
    let next_thread_id = (m.get_varint(4).unwrap_or((max_tid + 1) as u64) as u32).max(max_tid + 1);

    Ok(Some(LinkedTextThreadGraph {
        archive_id: obj.id,
        stories,
        frames,
        canvas_pages,
        next_thread_id,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linked_thread_graph_topology_mutations_and_wire_roundtrip() {
        let mut graph = LinkedTextThreadGraph::new(ObjectId(950));
        graph.insert_canvas_page(0, ObjectId(4));
        graph.insert_canvas_page(1, ObjectId(4));

        let f0 = LinkedTextFrame::new_box(
            ObjectId(701),
            0,
            0,
            ThreadColorTag::Blue,
            0,
            48.0,
            60.0,
            220.0,
            180.0,
        );
        let mut f1 = LinkedTextFrame::new_box(
            ObjectId(702),
            0,
            1,
            ThreadColorTag::Blue,
            1,
            48.0,
            60.0,
            460.0,
            200.0,
        );
        f1.columns = FrameColumnSpec::equal(2, 16.0);

        let tid1 = graph.create_thread(
            ObjectId(801),
            ThreadColorTag::Teal,
            "첫 번째 스레드 도입 문단입니다.\n두 번째 문단이 다음 페이지 다단 프레임으로 흘러갑니다.",
            vec![f0, f1],
        );
        assert_eq!(tid1, 1);

        let f2 = LinkedTextFrame::new_box(
            ObjectId(703),
            0,
            0,
            ThreadColorTag::Orange,
            1,
            48.0,
            300.0,
            220.0,
            120.0,
        );
        let tid2 = graph.create_thread(
            ObjectId(802),
            ThreadColorTag::Orange,
            "보조 기사 본문입니다.",
            vec![f2],
        );
        assert_eq!(tid2, 2);

        assert!(graph.merge_threads(tid1, tid2));
        assert_eq!(graph.ordered_frames_for_thread(tid1).len(), 3);
        assert!(!graph.stories.contains_key(&tid2));

        assert!(graph.reorder_frame_in_thread(ObjectId(703), 1));
        let order_ids: Vec<u64> = graph
            .ordered_frames_for_thread(tid1)
            .into_iter()
            .map(|f| f.frame_id.0)
            .collect();
        assert_eq!(order_ids, vec![701, 703, 702]);

        let budget = SecurityBudget::strict_default();
        assert!(graph.validate_budget(&budget).is_ok());

        let obj = encode_linked_thread_graph_object(&graph);
        let decoded = decode_linked_thread_graph_object(&obj).unwrap().unwrap();
        assert_eq!(decoded, graph);

        let subcols = decoded
            .frames
            .iter()
            .find(|f| f.frame_id == ObjectId(702))
            .unwrap()
            .subcolumn_rects_q26();
        assert_eq!(subcols.len(), 2);
        assert!(subcols[1].min_x.0 > subcols[0].max_x.0);
    }

    #[test]
    fn story_utf16_edit_shifts_paragraph_styles_and_hyperlinks() {
        let mut st = ThreadStoryStorage::new(ObjectId(810), 1, "제목 줄\n본문 링크 테스트");
        let body_style = ThreadParagraphStyle {
            font_size_pt: 11.5,
            ..ThreadParagraphStyle::default()
        };
        st.set_paragraph_style_at(5, body_style);
        st.hyperlinks.push(ThreadInlineLink {
            utf16_start: 8,
            utf16_end: 10,
            url: "https://example.org".to_string(),
        });

        st.replace_utf16_range(0, 2, "새 긴 제목");
        assert_eq!(st.paragraphs().len(), 2);
        assert_eq!(st.paragraphs()[0].text, "새 긴 제목 줄");
        assert_eq!(st.paragraph_styles[1].utf16_start, 9);
        assert_eq!(st.hyperlinks[0].utf16_start, 12);
        assert_eq!(st.hyperlinks[0].utf16_end, 14);
    }
}
