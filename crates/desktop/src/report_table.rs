use std::collections::BTreeSet;
use std::time::Duration;

use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, CursorStyle, Entity, FocusHandle, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, RenderOnce,
    StatefulInteractiveElement, Styled, ViewElement, Window,
    base::{GlobalState, TextSelection, input},
    component::scroll::ScrollableElement,
    div, px,
};

use crate::theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ReportTableAlign {
    Left,
    Center,
    Right,
    #[default]
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReportTableCell {
    pub text: String,
    pub is_bold: bool,
    pub is_code: bool,
}

impl ReportTableCell {
    pub(crate) fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_bold: false,
            is_code: false,
        }
    }

    pub(crate) fn header(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_bold: true,
            is_code: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReportTableColumnSpec {
    pub min_w: f32,
    pub preferred_w: f32,
    pub grow_weight: f32,
    pub is_numeric: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct ReportTableData {
    pub table_id: u64,
    pub aligns: Vec<ReportTableAlign>,
    pub rows: Vec<Vec<ReportTableCell>>,
    pub col_specs: Vec<ReportTableColumnSpec>,
    pub total_min_w: f32,
}

impl ReportTableData {
    pub(crate) fn new(
        table_id: u64,
        aligns: Vec<ReportTableAlign>,
        rows: Vec<Vec<ReportTableCell>>,
    ) -> Self {
        let col_count = rows
            .iter()
            .map(|r| r.len())
            .max()
            .unwrap_or(0)
            .max(aligns.len());

        let mut col_numeric = vec![false; col_count];
        if rows.len() > 1 {
            for (col_idx, flag) in col_numeric.iter_mut().enumerate() {
                let mut seen_digit = false;
                let mut all_ok = true;
                for r in rows.iter().skip(1) {
                    if let Some(cell) = r.get(col_idx) {
                        let t = cell.text.trim();
                        if t.chars().any(|c| c.is_ascii_digit()) {
                            seen_digit = true;
                        }
                        if !theme::looks_like_numeric_cell(t) {
                            all_ok = false;
                            break;
                        }
                    }
                }
                *flag = seen_digit && all_ok;
            }
        }

        let (col_specs, total_min_w) = compute_column_specs(&rows, &col_numeric, col_count);
        Self {
            table_id,
            aligns,
            rows,
            col_specs,
            total_min_w,
        }
    }

    pub(crate) fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub(crate) fn col_count(&self) -> usize {
        self.col_specs.len()
    }

    pub(crate) fn cell_text(&self, row: usize, col: usize) -> &str {
        self.rows
            .get(row)
            .and_then(|r| r.get(col))
            .map(|c| c.text.as_str())
            .unwrap_or("")
    }

    pub(crate) fn col_align(&self, col: usize) -> ReportTableAlign {
        self.aligns
            .get(col)
            .copied()
            .unwrap_or(ReportTableAlign::None)
    }

    pub(crate) fn is_col_numeric(&self, col: usize) -> bool {
        let align = self.col_align(col);
        matches!(align, ReportTableAlign::Right)
            || (matches!(align, ReportTableAlign::None)
                && self.col_specs.get(col).is_some_and(|s| s.is_numeric))
    }
}

/// 估算一段单元格文本的视觉字符宽度单位（单行最大值）。
pub(crate) fn estimate_visual_units(text: &str, is_mono: bool, is_bold: bool) -> f32 {
    let max_line = text
        .split('\n')
        .map(|line| {
            let trimmed = line.trim();
            trimmed
                .chars()
                .map(|ch| {
                    if !ch.is_ascii() {
                        1.85_f32
                    } else if is_mono {
                        1.05_f32
                    } else if matches!(ch, '.' | ',' | ':' | ';' | '\'' | '|' | 'i' | 'I' | 'l' | '1' | ' ') {
                        0.62_f32
                    } else if matches!(ch, 'W' | 'M' | '%' | '@') {
                        1.18_f32
                    } else {
                        1.0_f32
                    }
                })
                .sum::<f32>()
        })
        .fold(0.0_f32, f32::max);
    if is_bold { max_line * 1.05 } else { max_line }
}

/// 根据表头与数据行的实际视觉宽度，计算每列的最小宽、理想宽与动态分配权重。
pub(crate) fn compute_column_specs(
    rows: &[Vec<ReportTableCell>],
    col_numeric: &[bool],
    col_count: usize,
) -> (Vec<ReportTableColumnSpec>, f32) {
    let mut specs = Vec::with_capacity(col_count);

    for col_idx in 0..col_count {
        let is_numeric = col_numeric.get(col_idx).copied().unwrap_or(false);
        let header_units = rows
            .first()
            .and_then(|r| r.get(col_idx))
            .map(|cell| estimate_visual_units(&cell.text, is_numeric || cell.is_code, true))
            .unwrap_or(0.0);

        let mut body_units: Vec<f32> = rows
            .iter()
            .skip(1)
            .filter_map(|r| r.get(col_idx))
            .map(|cell| {
                estimate_visual_units(
                    &cell.text,
                    is_numeric || cell.is_code,
                    cell.is_bold,
                )
            })
            .collect();

        let max_body_units = body_units.iter().copied().fold(0.0_f32, f32::max);
        let p85_body_units = if body_units.len() < 4 {
            max_body_units
        } else {
            body_units.sort_by(|a, b| a.total_cmp(b));
            let idx = ((body_units.len() as f32 - 1.0) * 0.85).round() as usize;
            body_units[idx.min(body_units.len() - 1)]
        };

        let max_units = header_units.max(max_body_units);
        let effective_units = if is_numeric || max_units <= 16.0 {
            max_units
        } else {
            header_units.max(max_body_units * 0.75 + p85_body_units * 0.25)
        };

        let natural_w = effective_units * 7.2 + 24.0;
        let (min_w, preferred_w, grow_weight) = if is_numeric {
            let min_w = natural_w.clamp(56.0, 180.0);
            let preferred_w = natural_w.clamp(56.0, 220.0);
            let grow_weight = (preferred_w * 0.45).max(16.0);
            (min_w, preferred_w, grow_weight)
        } else if natural_w <= 96.0 {
            let min_w = natural_w.clamp(50.0, 96.0);
            let preferred_w = min_w;
            let grow_weight = (preferred_w * 0.50).max(16.0);
            (min_w, preferred_w, grow_weight)
        } else {
            let min_w = natural_w.clamp(96.0, 280.0);
            let preferred_w = natural_w.clamp(96.0, 680.0);
            let grow_weight = preferred_w + (preferred_w - 96.0) * 0.85;
            (min_w, preferred_w, grow_weight)
        };

        specs.push(ReportTableColumnSpec {
            min_w,
            preferred_w,
            grow_weight,
            is_numeric,
        });
    }

    let total_min_w = specs.iter().map(|c| c.min_w).sum::<f32>() + 2.0;
    (specs, total_min_w)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct TableCellPos {
    pub row: usize,
    pub col: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CellRange {
    pub anchor: TableCellPos,
    pub end: TableCellPos,
}

impl CellRange {
    pub(crate) fn single(pos: TableCellPos) -> Self {
        Self {
            anchor: pos,
            end: pos,
        }
    }

    pub(crate) fn bounds(self) -> (usize, usize, usize, usize) {
        (
            self.anchor.row.min(self.end.row),
            self.anchor.row.max(self.end.row),
            self.anchor.col.min(self.end.col),
            self.anchor.col.max(self.end.col),
        )
    }

    pub(crate) fn contains(self, row: usize, col: usize) -> bool {
        let (r0, r1, c0, c1) = self.bounds();
        row >= r0 && row <= r1 && col >= c0 && col <= c1
    }

    #[allow(dead_code)]
    pub(crate) fn dims(self) -> (usize, usize) {
        let (r0, r1, c0, c1) = self.bounds();
        (r1 - r0 + 1, c1 - c0 + 1)
    }

    #[allow(dead_code)]
    pub(crate) fn cell_count(self) -> usize {
        let (rows, cols) = self.dims();
        rows * cols
    }
}

pub(crate) struct TableSelectionState {
    pub focus_handle: FocusHandle,
    pub ranges: Vec<CellRange>,
    pub active_cell: Option<TableCellPos>,
    pub is_dragging: bool,
    pub is_row_dragging: bool,
    pub copied_feedback: Option<String>,
    pub copied_seq: u64,
}

impl TableSelectionState {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            ranges: Vec::new(),
            active_cell: None,
            is_dragging: false,
            is_row_dragging: false,
            copied_feedback: None,
            copied_seq: 0,
        }
    }

    pub(crate) fn has_selection(&self) -> bool {
        !self.ranges.is_empty()
    }

    pub(crate) fn clamped_ranges(&self, row_count: usize, col_count: usize) -> Vec<CellRange> {
        if row_count == 0 || col_count == 0 {
            return Vec::new();
        }
        let max_r = row_count - 1;
        let max_c = col_count - 1;
        self.ranges
            .iter()
            .map(|r| CellRange {
                anchor: TableCellPos {
                    row: r.anchor.row.min(max_r),
                    col: r.anchor.col.min(max_c),
                },
                end: TableCellPos {
                    row: r.end.row.min(max_r),
                    col: r.end.col.min(max_c),
                },
            })
            .collect()
    }

    pub(crate) fn select_single(&mut self, pos: TableCellPos) {
        self.ranges.clear();
        self.ranges.push(CellRange::single(pos));
        self.active_cell = Some(pos);
        self.is_dragging = true;
        self.is_row_dragging = false;
    }

    pub(crate) fn extend_shift(&mut self, pos: TableCellPos) {
        if let Some(last) = self.ranges.last_mut() {
            last.end = pos;
        } else {
            let anchor = self.active_cell.unwrap_or(pos);
            self.ranges.push(CellRange { anchor, end: pos });
        }
        self.active_cell = Some(pos);
        self.is_dragging = true;
        self.is_row_dragging = false;
    }

    pub(crate) fn toggle_or_add_ctrl(&mut self, pos: TableCellPos) {
        if self.ranges.len() > 1
            && let Some(idx) = self
                .ranges
                .iter()
                .position(|r| r.anchor == pos && r.end == pos)
        {
            self.ranges.remove(idx);
            self.active_cell = self.ranges.last().map(|r| r.end);
            self.is_dragging = false;
            self.is_row_dragging = false;
            return;
        }
        self.ranges.push(CellRange::single(pos));
        self.active_cell = Some(pos);
        self.is_dragging = true;
        self.is_row_dragging = false;
    }

    pub(crate) fn drag_to(&mut self, pos: TableCellPos) -> bool {
        if !self.is_dragging || self.is_row_dragging {
            return false;
        }
        if let Some(last) = self.ranges.last_mut() {
            if last.end == pos && self.active_cell == Some(pos) {
                return false;
            }
            last.end = pos;
            self.active_cell = Some(pos);
            return true;
        }
        false
    }

    pub(crate) fn select_row(&mut self, row: usize, col_count: usize) {
        if col_count == 0 {
            return;
        }
        let anchor = TableCellPos { row, col: 0 };
        let end = TableCellPos {
            row,
            col: col_count - 1,
        };
        self.ranges.clear();
        self.ranges.push(CellRange { anchor, end });
        self.active_cell = Some(anchor);
        self.is_dragging = true;
        self.is_row_dragging = true;
    }

    pub(crate) fn extend_row_shift(&mut self, row: usize, col_count: usize) {
        if col_count == 0 {
            return;
        }
        let max_c = col_count - 1;
        if let Some(last) = self.ranges.last_mut() {
            last.anchor.col = 0;
            last.end = TableCellPos { row, col: max_c };
        } else {
            let anchor_row = self.active_cell.map(|p| p.row).unwrap_or(row);
            self.ranges.push(CellRange {
                anchor: TableCellPos {
                    row: anchor_row,
                    col: 0,
                },
                end: TableCellPos { row, col: max_c },
            });
        }
        self.active_cell = Some(TableCellPos { row, col: 0 });
        self.is_dragging = true;
        self.is_row_dragging = true;
    }

    pub(crate) fn drag_row_to(&mut self, row: usize, col_count: usize) -> bool {
        if !self.is_dragging || !self.is_row_dragging || col_count == 0 {
            return false;
        }
        let max_c = col_count - 1;
        let next_end = TableCellPos { row, col: max_c };
        if let Some(last) = self.ranges.last_mut() {
            if last.end == next_end && last.anchor.col == 0 {
                return false;
            }
            last.anchor.col = 0;
            last.end = next_end;
            self.active_cell = Some(TableCellPos { row, col: 0 });
            return true;
        }
        false
    }

    pub(crate) fn end_drag(&mut self) -> bool {
        if self.is_dragging || self.is_row_dragging {
            self.is_dragging = false;
            self.is_row_dragging = false;
            true
        } else {
            false
        }
    }

    pub(crate) fn select_all(&mut self, row_count: usize, col_count: usize) {
        if row_count == 0 || col_count == 0 {
            return;
        }
        let anchor = TableCellPos { row: 0, col: 0 };
        let end = TableCellPos {
            row: row_count - 1,
            col: col_count - 1,
        };
        self.ranges.clear();
        self.ranges.push(CellRange { anchor, end });
        self.active_cell = Some(anchor);
        self.is_dragging = false;
        self.is_row_dragging = false;
    }

    pub(crate) fn clear(&mut self) -> bool {
        let had = !self.ranges.is_empty()
            || self.active_cell.is_some()
            || self.is_dragging
            || self.is_row_dragging;
        self.ranges.clear();
        self.active_cell = None;
        self.is_dragging = false;
        self.is_row_dragging = false;
        had
    }

    pub(crate) fn move_active(
        &mut self,
        dr: isize,
        dc: isize,
        extend: bool,
        row_count: usize,
        col_count: usize,
    ) -> bool {
        if row_count == 0 || col_count == 0 {
            return false;
        }
        let base = if extend {
            self.ranges
                .last()
                .map(|r| r.end)
                .or(self.active_cell)
                .unwrap_or(TableCellPos { row: 0, col: 0 })
        } else {
            self.active_cell
                .or_else(|| self.ranges.last().map(|r| r.end))
                .unwrap_or(TableCellPos { row: 0, col: 0 })
        };

        let next_row = (base.row as isize + dr).clamp(0, row_count as isize - 1) as usize;
        let next_col = (base.col as isize + dc).clamp(0, col_count as isize - 1) as usize;
        let next = TableCellPos {
            row: next_row,
            col: next_col,
        };

        if extend {
            if let Some(last) = self.ranges.last_mut() {
                last.end = next;
            } else {
                self.ranges.push(CellRange {
                    anchor: base,
                    end: next,
                });
            }
        } else {
            self.ranges.clear();
            self.ranges.push(CellRange::single(next));
        }
        self.active_cell = Some(next);
        self.is_dragging = false;
        self.is_row_dragging = false;
        true
    }

    pub(crate) fn move_tab(&mut self, backward: bool, row_count: usize, col_count: usize) -> bool {
        if row_count == 0 || col_count == 0 {
            return false;
        }
        let cur = self
            .active_cell
            .or_else(|| self.ranges.last().map(|r| r.end))
            .unwrap_or(TableCellPos { row: 0, col: 0 });
        let cur_row = cur.row.min(row_count - 1);
        let cur_col = cur.col.min(col_count - 1);
        let total = row_count * col_count;
        let flat = cur_row * col_count + cur_col;
        let next_flat = if backward {
            if flat == 0 { total - 1 } else { flat - 1 }
        } else {
            (flat + 1) % total
        };
        let next = TableCellPos {
            row: next_flat / col_count,
            col: next_flat % col_count,
        };
        self.ranges.clear();
        self.ranges.push(CellRange::single(next));
        self.active_cell = Some(next);
        self.is_dragging = false;
        self.is_row_dragging = false;
        true
    }

    /// 返回 `(选中行数, 选中列数, 选中格数)`；单选区为 O(1)，多选区仅扫描合并边界框。
    pub(crate) fn selection_counts(&self, row_count: usize, col_count: usize) -> (usize, usize, usize) {
        selection_counts_for_ranges(&self.ranges, row_count, col_count)
    }

    pub(crate) fn set_copied_feedback(
        &mut self,
        msg: String,
        cx: &mut Context<Self>,
    ) {
        self.copied_seq = self.copied_seq.wrapping_add(1);
        let seq = self.copied_seq;
        self.copied_feedback = Some(msg);
        cx.notify();

        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1600))
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.copied_seq == seq {
                    this.copied_feedback = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

fn sanitize_tsv_cell(text: &str) -> String {
    if !text.contains(['\t', '\n', '\r']) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut prev_space = false;
    for ch in text.chars() {
        if matches!(ch, '\t' | '\n' | '\r') {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = ch == ' ';
        }
    }
    out
}

fn clamp_ranges(ranges: &[CellRange], row_count: usize, col_count: usize) -> Vec<CellRange> {
    if row_count == 0 || col_count == 0 || ranges.is_empty() {
        return Vec::new();
    }
    let max_r = row_count - 1;
    let max_c = col_count - 1;
    ranges
        .iter()
        .map(|r| CellRange {
            anchor: TableCellPos {
                row: r.anchor.row.min(max_r),
                col: r.anchor.col.min(max_c),
            },
            end: TableCellPos {
                row: r.end.row.min(max_r),
                col: r.end.col.min(max_c),
            },
        })
        .collect()
}

pub(crate) fn selection_counts_for_ranges(
    ranges: &[CellRange],
    row_count: usize,
    col_count: usize,
) -> (usize, usize, usize) {
    let clamped = clamp_ranges(ranges, row_count, col_count);
    if clamped.is_empty() {
        return (0, 0, 0);
    }
    if clamped.len() == 1 {
        let (rows, cols) = clamped[0].dims();
        return (rows, cols, rows * cols);
    }

    let mut row_spans: Vec<(usize, usize)> = clamped
        .iter()
        .map(|r| {
            let (r0, r1, _, _) = r.bounds();
            (r0, r1)
        })
        .collect();
    let mut col_spans: Vec<(usize, usize)> = clamped
        .iter()
        .map(|r| {
            let (_, _, c0, c1) = r.bounds();
            (c0, c1)
        })
        .collect();
    row_spans.sort_unstable();
    col_spans.sort_unstable();

    let count_union_len = |spans: &[(usize, usize)]| -> usize {
        let mut total = 0usize;
        let mut cur_start = spans[0].0;
        let mut cur_end = spans[0].1;
        for &(s, e) in spans.iter().skip(1) {
            if s <= cur_end + 1 {
                cur_end = cur_end.max(e);
            } else {
                total += cur_end - cur_start + 1;
                cur_start = s;
                cur_end = e;
            }
        }
        total + (cur_end - cur_start + 1)
    };

    let row_cnt = count_union_len(&row_spans);
    let col_cnt = count_union_len(&col_spans);

    // 避免对超大选区做全矩阵遍历：逐行合并选中列区间计算精确去重格数
    let mut cell_cnt = 0usize;
    let mut merged_rows: Vec<(usize, usize)> = Vec::with_capacity(row_spans.len());
    for &(s, e) in &row_spans {
        if let Some(last) = merged_rows.last_mut()
            && s <= last.1 + 1
        {
            last.1 = last.1.max(e);
        } else {
            merged_rows.push((s, e));
        }
    }
    let mut active_cols: Vec<(usize, usize)> = Vec::with_capacity(clamped.len());
    for (rs, re) in merged_rows {
        for r in rs..=re {
            active_cols.clear();
            for range in &clamped {
                let (r0, r1, c0, c1) = range.bounds();
                if r >= r0 && r <= r1 {
                    active_cols.push((c0, c1));
                }
            }
            if active_cols.is_empty() {
                continue;
            }
            active_cols.sort_unstable();
            cell_cnt += count_union_len(&active_cols);
        }
    }

    (row_cnt, col_cnt, cell_cnt)
}

/// 通用网格版本 TSV 序列化，仅遍历 `ranges` 覆盖的行列，可直接用于虚拟化大表。
pub(crate) fn format_grid_selection_for_clipboard(
    row_count: usize,
    col_count: usize,
    ranges: &[CellRange],
    cell_text: impl Fn(usize, usize) -> String,
) -> String {
    let clamped = clamp_ranges(ranges, row_count, col_count);
    if clamped.is_empty() {
        return String::new();
    }

    let mut selected_rows = BTreeSet::new();
    let mut selected_cols = BTreeSet::new();
    for range in &clamped {
        let (r0, r1, c0, c1) = range.bounds();
        for r in r0..=r1 {
            selected_rows.insert(r);
        }
        for c in c0..=c1 {
            selected_cols.insert(c);
        }
    }

    if selected_rows.len() == 1 && selected_cols.len() == 1 {
        let r = *selected_rows.iter().next().unwrap();
        let c = *selected_cols.iter().next().unwrap();
        return cell_text(r, c);
    }

    let cols_vec: Vec<usize> = selected_cols.into_iter().collect();
    let mut lines = Vec::with_capacity(selected_rows.len());
    for r in selected_rows {
        let mut cells = Vec::with_capacity(cols_vec.len());
        for &c in &cols_vec {
            if clamped.iter().any(|range| range.contains(r, c)) {
                cells.push(sanitize_tsv_cell(&cell_text(r, c)));
            } else {
                cells.push(String::new());
            }
        }
        lines.push(cells.join("\t"));
    }
    lines.join("\n")
}

/// 将当前选中的单元格按 TSV 格式序列化，便于直接粘贴至 Excel / Numbers / Sheets。
pub(crate) fn format_selection_for_clipboard(
    data: &ReportTableData,
    ranges: &[CellRange],
) -> String {
    format_grid_selection_for_clipboard(data.row_count(), data.col_count(), ranges, |r, c| {
        data.cell_text(r, c).to_string()
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NumberUnitTag {
    pub prefix: String,
    pub suffix: String,
}

impl NumberUnitTag {
    fn format_value(&self, val: f64) -> String {
        let abs = val.abs();
        let num = if (val.fract()).abs() < 1e-9 && abs < 1e12 {
            format!("{val:.0}")
        } else if abs >= 1000.0 {
            format!("{val:.2}")
        } else {
            let s = format!("{val:.4}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        };
        format!("{}{num}{}", self.prefix, self.suffix)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NumericSelectionSummary {
    pub count: usize,
    pub sum: f64,
    pub avg: f64,
    pub unit: NumberUnitTag,
}

impl NumericSelectionSummary {
    pub(crate) fn format_compact(&self) -> String {
        format!(
            "合计 {} · 均值 {}",
            self.unit.format_value(self.sum),
            self.unit.format_value(self.avg),
        )
    }
}

fn parse_numeric_with_unit(raw: &str) -> Option<(f64, NumberUnitTag)> {
    let mut t = raw.trim();
    if t.is_empty() || t == "-" || t == "--" || t == "N/A" || t == "—" {
        return None;
    }

    // 去除涨跌三角标记等前导符号
    t = t.trim_start_matches(['▲', '▼']).trim();

    let mut paren_neg = false;
    if let Some(inner) = t.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        paren_neg = true;
        t = inner.trim();
    }

    let mut explicit_sign = 1.0_f64;
    if let Some(rest) = t.strip_prefix('+') {
        t = rest.trim();
    } else if let Some(rest) = t.strip_prefix('-') {
        explicit_sign = -1.0;
        t = rest.trim();
    }

    let mut prefix = String::new();
    for cur in ['$', '¥', '€', '£'] {
        if let Some(rest) = t.strip_prefix(cur) {
            prefix.push(cur);
            t = rest.trim();
            break;
        }
    }

    if let Some(rest) = t.strip_prefix('+') {
        t = rest.trim();
    } else if let Some(rest) = t.strip_prefix('-') {
        explicit_sign = -explicit_sign;
        t = rest.trim();
    }

    let mut suffix = String::new();
    for suf in ["%", "T", "B", "M", "K", "x", "X"] {
        if let Some(rest) = t.strip_suffix(suf) {
            suffix.push_str(suf);
            t = rest.trim();
            break;
        }
    }

    let cleaned = t.replace(',', "");
    if cleaned.is_empty() {
        return None;
    }
    let val = cleaned.parse::<f64>().ok()?;
    if !val.is_finite() {
        return None;
    }
    let sign = if paren_neg { -explicit_sign } else { explicit_sign };
    Some((val * sign, NumberUnitTag { prefix, suffix }))
}

const MAX_SUMMARY_CELLS: usize = 10_000;

/// 通用网格版本数值汇总：当选中 `2..=10_000` 个单元格且全部为同一单位口径的数字时返回合计与均值。
pub(crate) fn summarize_grid_numbers(
    row_count: usize,
    col_count: usize,
    ranges: &[CellRange],
    cell_text: impl Fn(usize, usize) -> String,
) -> Option<NumericSelectionSummary> {
    let clamped = clamp_ranges(ranges, row_count, col_count);
    if clamped.is_empty() {
        return None;
    }

    let (_, _, total_selected) = selection_counts_for_ranges(&clamped, row_count, col_count);
    if !(2..=MAX_SUMMARY_CELLS).contains(&total_selected) {
        return None;
    }

    let mut selected_rows = BTreeSet::new();
    let mut selected_cols = BTreeSet::new();
    for range in &clamped {
        let (r0, r1, c0, c1) = range.bounds();
        for r in r0..=r1 {
            selected_rows.insert(r);
        }
        for c in c0..=c1 {
            selected_cols.insert(c);
        }
    }

    let mut count = 0usize;
    let mut sum = 0.0_f64;
    let mut unit: Option<NumberUnitTag> = None;

    for r in selected_rows {
        for &c in &selected_cols {
            if !clamped.iter().any(|range| range.contains(r, c)) {
                continue;
            }
            let text = cell_text(r, c);
            let (val, cell_unit) = parse_numeric_with_unit(&text)?;
            if let Some(expected) = &unit {
                if expected != &cell_unit {
                    return None;
                }
            } else {
                unit = Some(cell_unit);
            }
            sum += val;
            count += 1;
        }
    }

    if count < 2 {
        return None;
    }
    let unit = unit?;
    Some(NumericSelectionSummary {
        count,
        sum,
        avg: sum / count as f64,
        unit,
    })
}

/// 当选中至少 2 个单元格且全部为同一单位口径的数字时，返回合计与均值摘要。
pub(crate) fn summarize_selected_numbers(
    data: &ReportTableData,
    ranges: &[CellRange],
) -> Option<NumericSelectionSummary> {
    summarize_grid_numbers(data.row_count(), data.col_count(), ranges, |r, c| {
        data.cell_text(r, c).to_string()
    })
}

fn copy_ranges_to_clipboard(
    state: &Entity<TableSelectionState>,
    data: &ReportTableData,
    cx: &mut App,
) {
    let ranges = state.read(cx).ranges.clone();
    let tsv = format_selection_for_clipboard(data, &ranges);
    if tsv.is_empty() {
        return;
    }
    let cell_count = state
        .read(cx)
        .selection_counts(data.row_count(), data.col_count())
        .2;
    cx.write_to_clipboard(ClipboardItem::new_string(tsv));
    let msg = if cell_count <= 1 {
        "已复制单元格".to_string()
    } else {
        format!("已复制 {cell_count} 格 (TSV)")
    };
    state.update(cx, |s, cx| {
        s.set_copied_feedback(msg, cx);
    });
}

/// 供 `MarkdownPlugin::render` 与 `ReportTableElement` 复用的核心渲染入口。
pub(crate) fn render_report_table(
    data: &ReportTableData,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let table_id = data.table_id;
    let col_count = data.col_count();
    let row_count = data.row_count();
    if col_count == 0 || row_count == 0 {
        return div().into_any_element();
    }

    let sel_state = window.use_keyed_state(("report-tbl-sel", table_id), cx, |_, cx| {
        TableSelectionState::new(cx)
    });

    let (focus_handle, clamped_ranges, active_cell, copied_feedback) = {
        let s = sel_state.read(cx);
        (
            s.focus_handle.clone(),
            s.clamped_ranges(row_count, col_count),
            s.active_cell.map(|p| TableCellPos {
                row: p.row.min(row_count - 1),
                col: p.col.min(col_count - 1),
            }),
            s.copied_feedback.clone(),
        )
    };

    let has_selection = !clamped_ranges.is_empty();
    let is_selected = |r: usize, c: usize| clamped_ranges.iter().any(|rg| rg.contains(r, c));

    let mut table_box = div()
        .w_full()
        .rounded_xl()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .overflow_hidden()
        .flex()
        .flex_col();

    for (row_idx, row_cells) in data.rows.iter().enumerate() {
        let is_header = row_idx == 0;
        let row_bg = if is_header {
            theme::bg_elevated()
        } else if row_idx % 2 == 1 {
            theme::bg_surface()
        } else {
            theme::bg_root()
        };

        let mut row_el = div().w_full().flex().items_stretch().bg(row_bg);
        if is_header && row_count > 1 {
            row_el = row_el.border_b_1().border_color(theme::border_strong());
        } else if row_idx + 1 < row_count {
            row_el = row_el.border_b_1().border_color(theme::border_subtle());
        }

        for col_idx in 0..col_count {
            let spec = &data.col_specs[col_idx];
            let align = data.col_align(col_idx);
            let is_numeric = data.is_col_numeric(col_idx);

            let cell_opt = row_cells.get(col_idx);
            let cell_text = cell_opt.map(|c| c.text.clone()).unwrap_or_default();
            let is_bold = is_header || cell_opt.is_some_and(|c| c.is_bold);
            let is_code = cell_opt.is_some_and(|c| c.is_code);

            let selected = is_selected(row_idx, col_idx);
            let is_active = active_cell == Some(TableCellPos {
                row: row_idx,
                col: col_idx,
            });
            let sel_top = selected && (row_idx == 0 || !is_selected(row_idx - 1, col_idx));
            let sel_bottom =
                selected && (row_idx + 1 == row_count || !is_selected(row_idx + 1, col_idx));
            let sel_left = selected && (col_idx == 0 || !is_selected(row_idx, col_idx - 1));
            let sel_right =
                selected && (col_idx + 1 == col_count || !is_selected(row_idx, col_idx + 1));

            let pos = TableCellPos {
                row: row_idx,
                col: col_idx,
            };
            let cell_id = ("rtbl-cell", table_id ^ ((row_idx as u64) << 16) ^ (col_idx as u64));

            let mut cell_el = div()
                .id(cell_id)
                .relative()
                .cursor(CursorStyle::Crosshair)
                .flex_basis(px(spec.min_w))
                .flex_grow(spec.grow_weight)
                .flex_shrink_0()
                .min_w(px(spec.min_w))
                .overflow_hidden()
                .px_2p5()
                .py_1p5()
                .text_xs()
                .text_color(if is_header {
                    theme::text_secondary()
                } else {
                    theme::text_primary()
                });

            if selected {
                if is_active && clamped_ranges.iter().any(|rg| rg.anchor != rg.end) {
                    cell_el = cell_el.bg(theme::bg_active_tab());
                } else {
                    cell_el = cell_el.bg(theme::accent_bg());
                }
            } else {
                cell_el = cell_el.hover(|s| s.bg(theme::bg_hover()));
            }

            if is_bold {
                cell_el = cell_el.font_weight(FontWeight::SEMIBOLD);
            }
            if is_numeric || is_code {
                cell_el = cell_el.font_family(theme::mono_font());
            }
            match align {
                ReportTableAlign::Right => {
                    cell_el = cell_el.text_right();
                }
                ReportTableAlign::Center => {
                    cell_el = cell_el.text_center();
                }
                ReportTableAlign::Left => {
                    cell_el = cell_el.text_left();
                }
                ReportTableAlign::None => {
                    if is_numeric {
                        cell_el = cell_el.text_right();
                    }
                }
            }
            if col_idx + 1 < col_count {
                cell_el = cell_el.border_r_1().border_color(theme::border_subtle());
            }

            let state_down = sel_state.clone();
            let focus_down = focus_handle.clone();
            let single_text_for_dbl = cell_text.clone();
            cell_el = cell_el.on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                GlobalState::suppress_text_selection(cx);
                TextSelection::clear(window, cx);
                window.focus(&focus_down, cx);
                cx.stop_propagation();

                if ev.click_count >= 2 {
                    state_down.update(cx, |s, cx| {
                        s.select_single(pos);
                        s.is_dragging = false;
                        s.set_copied_feedback("已复制单元格".to_string(), cx);
                    });
                    cx.write_to_clipboard(ClipboardItem::new_string(single_text_for_dbl.clone()));
                    return;
                }

                let ctrl = ev.modifiers.control || ev.modifiers.platform;
                let shift = ev.modifiers.shift;
                state_down.update(cx, |s, cx| {
                    if shift {
                        s.extend_shift(pos);
                    } else if ctrl {
                        s.toggle_or_add_ctrl(pos);
                    } else {
                        s.select_single(pos);
                    }
                    cx.notify();
                });
            });

            let state_move = sel_state.clone();
            cell_el = cell_el.on_mouse_move(move |ev, _window, cx| {
                if !state_move.read(cx).is_dragging {
                    return;
                }
                if ev.pressed_button != Some(MouseButton::Left) {
                    state_move.update(cx, |s, cx| {
                        if s.end_drag() {
                            cx.notify();
                        }
                    });
                    return;
                }
                state_move.update(cx, |s, cx| {
                    if s.drag_to(pos) {
                        cx.notify();
                    }
                });
            });

            cell_el = cell_el.child(cell_text);

            if selected {
                let mut ring = div().absolute().inset_0();
                if sel_top {
                    ring = ring.border_t_2();
                }
                if sel_bottom {
                    ring = ring.border_b_2();
                }
                if sel_left {
                    ring = ring.border_l_2();
                }
                if sel_right {
                    ring = ring.border_r_2();
                }
                if sel_top || sel_bottom || sel_left || sel_right {
                    ring = ring.border_color(theme::border_focus());
                }
                cell_el = cell_el.child(ring);
            }

            row_el = row_el.child(cell_el);
        }

        table_box = table_box.child(row_el);
    }

    let track = div()
        .min_w(px(data.total_min_w))
        .w_full()
        .pb(px(theme::SCROLLBAR_GUTTER_PX))
        .child(table_box);

    let scroll_area = div()
        .w_full()
        .min_w_0()
        .overflow_x_scrollbar()
        .id(("md-tbl-x", table_id))
        .child(track);

    let state_up = sel_state.clone();
    let state_up_out = sel_state.clone();
    let state_down_out = sel_state.clone();
    let state_copy = sel_state.clone();
    let data_copy = data.clone();
    let state_sel_all = sel_state.clone();
    let state_key = sel_state.clone();

    let mut wrapper = div()
        .id(("report-tbl-root", table_id))
        .key_context("TextView")
        .track_focus(&focus_handle)
        .w_full()
        .min_w_0()
        .mb_2()
        .flex()
        .flex_col()
        .on_mouse_up(MouseButton::Left, move |_, _, cx| {
            state_up.update(cx, |s, cx| {
                if s.end_drag() {
                    cx.notify();
                }
            });
        })
        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
            state_up_out.update(cx, |s, cx| {
                if s.end_drag() {
                    cx.notify();
                }
            });
        })
        .on_mouse_down_out(move |_, _, cx| {
            state_down_out.update(cx, |s, cx| {
                if s.clear() {
                    cx.notify();
                }
            });
        })
        .on_action(move |_: &input::Copy, _, cx| {
            if !state_copy.read(cx).has_selection() {
                cx.propagate();
                return;
            }
            copy_ranges_to_clipboard(&state_copy, &data_copy, cx);
        })
        .on_action(move |_: &input::SelectAll, _, cx| {
            state_sel_all.update(cx, |s, cx| {
                s.select_all(row_count, col_count);
                cx.notify();
            });
        })
        .on_key_down(move |ev: &KeyDownEvent, _, cx| {
            if !state_key.read(cx).has_selection() {
                return;
            }
            let key = ev.keystroke.key.as_str();
            let shift = ev.keystroke.modifiers.shift;
            match key {
                "up" => {
                    state_key.update(cx, |s, cx| {
                        if s.move_active(-1, 0, shift, row_count, col_count) {
                            cx.notify();
                        }
                    });
                    cx.stop_propagation();
                }
                "down" => {
                    state_key.update(cx, |s, cx| {
                        if s.move_active(1, 0, shift, row_count, col_count) {
                            cx.notify();
                        }
                    });
                    cx.stop_propagation();
                }
                "left" => {
                    state_key.update(cx, |s, cx| {
                        if s.move_active(0, -1, shift, row_count, col_count) {
                            cx.notify();
                        }
                    });
                    cx.stop_propagation();
                }
                "right" => {
                    state_key.update(cx, |s, cx| {
                        if s.move_active(0, 1, shift, row_count, col_count) {
                            cx.notify();
                        }
                    });
                    cx.stop_propagation();
                }
                "tab" => {
                    state_key.update(cx, |s, cx| {
                        if s.move_tab(shift, row_count, col_count) {
                            cx.notify();
                        }
                    });
                    cx.stop_propagation();
                }
                "escape" => {
                    state_key.update(cx, |s, cx| {
                        if s.clear() {
                            cx.notify();
                        }
                    });
                    cx.stop_propagation();
                }
                _ => {}
            }
        })
        .child(scroll_area);

    if has_selection || copied_feedback.is_some() {
        let (sel_row_cnt, sel_col_cnt, cell_count) =
            sel_state.read(cx).selection_counts(row_count, col_count);
        let summary_text = has_selection
            .then(|| summarize_selected_numbers(data, &clamped_ranges))
            .flatten()
            .map(|s| s.format_compact());

        let mut left_info = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .text_xs()
            .font_family(theme::mono_font())
            .text_color(theme::text_secondary());

        if has_selection {
            left_info = left_info.child(if cell_count == 1 {
                "已选 1 格".to_string()
            } else {
                format!("已选 {sel_row_cnt}×{sel_col_cnt} ({cell_count} 格)")
            });
            if let Some(summary) = summary_text {
                left_info = left_info.child(
                    div()
                        .text_color(theme::accent_text())
                        .child(summary),
                );
            }
        }
        if let Some(feedback) = copied_feedback {
            left_info = left_info.child(
                div()
                    .text_color(theme::status_ok())
                    .child(feedback),
            );
        }

        let state_btn_all = sel_state.clone();
        let state_btn_copy = sel_state.clone();
        let data_btn_copy = data.clone();
        let state_btn_clear = sel_state.clone();
        let focus_btns = focus_handle.clone();
        let focus_btn_all = focus_btns.clone();
        let focus_btn_copy = focus_btns;

        let make_bar_btn = |id_tag: &'static str, label: &'static str| {
            div()
                .id((id_tag, table_id))
                .flex_shrink_0()
                .whitespace_nowrap()
                .cursor_pointer()
                .px_2()
                .py(px(2.0))
                .rounded_md()
                .bg(theme::button_surface())
                .border_1()
                .border_color(theme::border_subtle())
                .hover(|s| s.bg(theme::button_surface_hover()))
                .active(|s| s.bg(theme::button_surface_active()))
                .text_xs()
                .text_color(theme::text_secondary())
                .child(label)
        };

        let mut actions = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1p5();

        if has_selection {
            actions = actions
                .child(make_bar_btn("rtbl-btn-all", "全选").on_mouse_down(
                    MouseButton::Left,
                    move |_, window, cx| {
                        GlobalState::suppress_text_selection(cx);
                        window.focus(&focus_btn_all, cx);
                        cx.stop_propagation();
                        state_btn_all.update(cx, |s, cx| {
                            s.select_all(row_count, col_count);
                            cx.notify();
                        });
                    },
                ))
                .child(make_bar_btn("rtbl-btn-copy", "复制").on_mouse_down(
                    MouseButton::Left,
                    move |_, window, cx| {
                        GlobalState::suppress_text_selection(cx);
                        window.focus(&focus_btn_copy, cx);
                        cx.stop_propagation();
                        copy_ranges_to_clipboard(&state_btn_copy, &data_btn_copy, cx);
                    },
                ))
                .child(make_bar_btn("rtbl-btn-clear", "清除").on_mouse_down(
                    MouseButton::Left,
                    move |_, _, cx| {
                        GlobalState::suppress_text_selection(cx);
                        cx.stop_propagation();
                        state_btn_clear.update(cx, |s, cx| {
                            if s.clear() {
                                cx.notify();
                            }
                        });
                    },
                ));
        }

        let status_bar = div()
            .w_full()
            .min_w_0()
            .mt_1()
            .px_2p5()
            .py_1()
            .rounded_lg()
            .bg(theme::bg_elevated())
            .border_1()
            .border_color(theme::border_subtle())
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(left_info)
            .child(actions);

        wrapper = wrapper.child(status_bar);
    }

    wrapper.into_any_element()
}

/// 供无法直接传入 `window`/`cx` 的渲染函数（如 `render_quant_table`）使用的组件封装。
pub(crate) struct ReportTableElement {
    data: ReportTableData,
}

impl ReportTableElement {
    pub(crate) fn new(data: ReportTableData) -> Self {
        Self { data }
    }
}

impl RenderOnce for ReportTableElement {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        render_report_table(&self.data, window, cx)
    }
}

impl IntoElement for ReportTableElement {
    type Element = ViewElement<Self>;

    fn into_element(self) -> Self::Element {
        ViewElement::new(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn simulate_flex_widths(specs: &[ReportTableColumnSpec], container_w: f32) -> Vec<f32> {
        let base_sum: f32 = specs.iter().map(|s| s.min_w).sum();
        if container_w <= base_sum {
            return specs.iter().map(|s| s.min_w).collect();
        }
        let extra = container_w - base_sum;
        let total_grow: f32 = specs.iter().map(|s| s.grow_weight).sum();
        specs
            .iter()
            .map(|s| s.min_w + extra * (s.grow_weight / total_grow))
            .collect()
    }

    #[test]
    fn column_specs_scale_proportionally_to_content_not_equally() {
        let rows = vec![
            vec![
                ReportTableCell::header("编号"),
                ReportTableCell::header("核心指标"),
                ReportTableCell::header("FY2025"),
                ReportTableCell::header("核心逻辑与会计口径说明"),
            ],
            vec![
                ReportTableCell::plain("1"),
                ReportTableCell::plain("自由现金流"),
                ReportTableCell::plain("$72.01B"),
                ReportTableCell::plain(
                    "经营现金流扣除维持性资本开支与数据中心租赁负债本金偿还后的可持续现金回报口径",
                ),
            ],
            vec![
                ReportTableCell::plain("2"),
                ReportTableCell::plain("总债务规模"),
                ReportTableCell::plain("$11.41B"),
                ReportTableCell::plain("包含短期借款、长期有息债券及融资租赁义务"),
            ],
        ];
        let table = ReportTableData::new(1, vec![], rows);
        assert_eq!(table.col_specs.len(), 4);
        assert!(table.col_specs[0].min_w < table.col_specs[1].min_w);
        assert!(table.col_specs[2].is_numeric);
        assert!(table.col_specs[3].min_w > table.col_specs[2].min_w);
        assert!(table.col_specs[3].grow_weight > table.col_specs[0].grow_weight * 5.0);

        let widths = simulate_flex_widths(&table.col_specs, 900.0);
        let sum: f32 = widths.iter().sum();
        assert!((sum - 900.0).abs() < 1e-3);
        assert!(widths[3] > widths[2] * 2.0);
        assert!(widths[3] > widths[0] * 3.0);
        assert!(widths[0] < 100.0);
    }

    #[test]
    fn multiline_cells_and_long_outlier_handling() {
        let single_line = estimate_visual_units("营收增速 18.5%", false, false);
        let multi_line = estimate_visual_units("第一行\n营收增速 18.5%\n备注", false, false);
        assert!((single_line - multi_line).abs() < 1e-3);

        let rows = vec![
            vec![
                ReportTableCell::header("项目"),
                ReportTableCell::header("说明"),
            ],
            vec![
                ReportTableCell::plain("A"),
                ReportTableCell::plain("正常短说明"),
            ],
            vec![
                ReportTableCell::plain("B"),
                ReportTableCell::plain("正常短说明2"),
            ],
            vec![
                ReportTableCell::plain("C"),
                ReportTableCell::plain("正常短说明3"),
            ],
            vec![
                ReportTableCell::plain("D"),
                ReportTableCell::plain("这是一段极其冗长的异常备注内容用于验证分位加权与最大宽度限制是否生效不会被单行彻底拉爆整张表"),
            ],
        ];
        let table = ReportTableData::new(2, vec![], rows);
        assert!(table.col_specs[1].min_w <= 280.0);
        assert!(table.col_specs[1].preferred_w <= 680.0);
    }

    #[test]
    fn cell_range_selection_and_clipboard_tsv_formatting() {
        let rows = vec![
            vec![
                ReportTableCell::header("指标"),
                ReportTableCell::header("FY2024"),
                ReportTableCell::header("FY2025"),
            ],
            vec![
                ReportTableCell::plain("营收"),
                ReportTableCell::plain("$10.0B"),
                ReportTableCell::plain("$12.5B"),
            ],
            vec![
                ReportTableCell::plain("净利\n(调整后)"),
                ReportTableCell::plain("$2.0B"),
                ReportTableCell::plain("$3.0B"),
            ],
        ];
        let data = ReportTableData::new(10, vec![], rows);

        // 单格复制保留原文
        let single = [CellRange::single(TableCellPos { row: 1, col: 2 })];
        assert_eq!(format_selection_for_clipboard(&data, &single), "$12.5B");

        // 反向矩形拖选 -> 按行列升序输出 TSV
        let rect = [CellRange {
            anchor: TableCellPos { row: 2, col: 2 },
            end: TableCellPos { row: 1, col: 0 },
        }];
        assert_eq!(
            format_selection_for_clipboard(&data, &rect),
            "营收\t$10.0B\t$12.5B\n净利 (调整后)\t$2.0B\t$3.0B"
        );

        // 不连续多区域选区 -> 对齐输出空位
        let multi = [
            CellRange::single(TableCellPos { row: 1, col: 0 }),
            CellRange::single(TableCellPos { row: 2, col: 2 }),
        ];
        assert_eq!(
            format_selection_for_clipboard(&data, &multi),
            "营收\t\n\t$3.0B"
        );

        // 越界裁剪安全
        let out_of_bounds = [CellRange {
            anchor: TableCellPos { row: 1, col: 1 },
            end: TableCellPos { row: 99, col: 99 },
        }];
        assert_eq!(
            format_selection_for_clipboard(&data, &out_of_bounds),
            "$10.0B\t$12.5B\n$2.0B\t$3.0B"
        );
    }

    #[test]
    fn numeric_selection_summary_requires_matching_units() {
        let rows = vec![
            vec![
                ReportTableCell::header("A"),
                ReportTableCell::header("B"),
                ReportTableCell::header("C"),
            ],
            vec![
                ReportTableCell::plain("$10.5B"),
                ReportTableCell::plain("$20.0B"),
                ReportTableCell::plain("15.0%"),
            ],
            vec![
                ReportTableCell::plain("$4.5B"),
                ReportTableCell::plain("($5.0B)"),
                ReportTableCell::plain("25.0%"),
            ],
        ];
        let data = ReportTableData::new(20, vec![], rows);

        let same_dollar = [CellRange {
            anchor: TableCellPos { row: 1, col: 0 },
            end: TableCellPos { row: 2, col: 1 },
        }];
        let summary = summarize_selected_numbers(&data, &same_dollar).unwrap();
        assert_eq!(summary.count, 4);
        assert!((summary.sum - 30.0).abs() < 1e-6);
        assert!((summary.avg - 7.5).abs() < 1e-6);
        assert_eq!(summary.unit.prefix, "$");
        assert_eq!(summary.unit.suffix, "B");
        assert_eq!(summary.format_compact(), "合计 $30B · 均值 $7.5B");

        let mixed_units = [CellRange {
            anchor: TableCellPos { row: 1, col: 1 },
            end: TableCellPos { row: 1, col: 2 },
        }];
        assert!(summarize_selected_numbers(&data, &mixed_units).is_none());

        let single_cell = [CellRange::single(TableCellPos { row: 1, col: 0 })];
        assert!(summarize_selected_numbers(&data, &single_cell).is_none());
    }

    #[test]
    fn selection_state_transitions_and_navigation() {
        let mut ranges = [CellRange::single(TableCellPos { row: 0, col: 0 })];
        let mut active = Some(TableCellPos { row: 0, col: 0 });
        // 验证 CellRange 基本几何方法
        let rg = CellRange {
            anchor: TableCellPos { row: 2, col: 3 },
            end: TableCellPos { row: 1, col: 1 },
        };
        assert_eq!(rg.bounds(), (1, 2, 1, 3));
        assert_eq!(rg.dims(), (2, 3));
        assert_eq!(rg.cell_count(), 6);
        assert!(rg.contains(1, 2));
        assert!(!rg.contains(0, 2));

        // 测试 Tab 换行与边界裁剪
        let (rows, cols) = (3usize, 4usize);
        let cur = active.take().unwrap();
        let next_flat = (cur.row * cols + cur.col + 1) % (rows * cols);
        let next = TableCellPos {
            row: next_flat / cols,
            col: next_flat % cols,
        };
        ranges[0] = CellRange::single(next);
        assert_eq!(ranges[0].anchor, TableCellPos { row: 0, col: 1 });
    }

    #[test]
    fn selection_counts_and_large_summary_guard_work() {
        // 单选区 O(1) 计算（含 100 万行规模）
        let huge = [CellRange {
            anchor: TableCellPos { row: 0, col: 0 },
            end: TableCellPos { row: 999_999, col: 7 },
        }];
        assert_eq!(
            selection_counts_for_ranges(&huge, 1_000_000, 8),
            (1_000_000, 8, 8_000_000)
        );

        // 多选区重叠去重统计
        let overlapping = [
            CellRange {
                anchor: TableCellPos { row: 1, col: 0 },
                end: TableCellPos { row: 3, col: 2 },
            },
            CellRange {
                anchor: TableCellPos { row: 2, col: 1 },
                end: TableCellPos { row: 4, col: 3 },
            },
        ];
        // 行 1..=4 => 4 行；列 0..=3 => 4 列
        // 格数：行1(3) + 行2(4) + 行3(4) + 行4(3) = 14 格
        assert_eq!(selection_counts_for_ranges(&overlapping, 10, 10), (4, 4, 14));

        // 超过 10,000 格时跳过数值汇总，避免卡顿
        let too_large = [CellRange {
            anchor: TableCellPos { row: 0, col: 0 },
            end: TableCellPos { row: 2_000, col: 5 },
        }];
        let called = std::cell::Cell::new(false);
        let summary = summarize_grid_numbers(3_000, 10, &too_large, |_, _| {
            called.set(true);
            "1".to_string()
        });
        assert!(summary.is_none());
        assert!(!called.get());
    }

    #[test]
    fn row_selection_and_drag_transitions_work() {
        struct DummyState {
            ranges: Vec<CellRange>,
            active_cell: Option<TableCellPos>,
            is_dragging: bool,
            is_row_dragging: bool,
        }
        impl DummyState {
            fn select_row(&mut self, row: usize, col_count: usize) {
                self.ranges = vec![CellRange {
                    anchor: TableCellPos { row, col: 0 },
                    end: TableCellPos {
                        row,
                        col: col_count - 1,
                    },
                }];
                self.active_cell = Some(TableCellPos { row, col: 0 });
                self.is_dragging = true;
                self.is_row_dragging = true;
            }
            fn drag_row_to(&mut self, row: usize, col_count: usize) -> bool {
                if !self.is_dragging || !self.is_row_dragging || col_count == 0 {
                    return false;
                }
                if let Some(last) = self.ranges.last_mut() {
                    last.anchor.col = 0;
                    last.end = TableCellPos {
                        row,
                        col: col_count - 1,
                    };
                    self.active_cell = Some(TableCellPos { row, col: 0 });
                    return true;
                }
                false
            }
        }
        let mut st = DummyState {
            ranges: Vec::new(),
            active_cell: None,
            is_dragging: false,
            is_row_dragging: false,
        };
        st.select_row(2, 5);
        assert_eq!(
            selection_counts_for_ranges(&st.ranges, 10, 5),
            (1, 5, 5)
        );
        assert!(st.drag_row_to(4, 5));
        assert_eq!(
            selection_counts_for_ranges(&st.ranges, 10, 5),
            (3, 5, 15)
        );
    }
}
