use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::{GlobalState, InteractiveElementExt as _, TextSelection, input};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::{
    AnyElement, App, ClipboardItem, CursorStyle, Entity, FontWeight, Hsla, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, ParentElement, RenderOnce, ScrollHandle,
    ScrollStrategy, StatefulInteractiveElement, Styled, UniformListScrollHandle, ViewElement,
    Window, div, prelude::FluentBuilder as _, px, uniform_list,
};
use serde_json::Value;

use crate::report_table::{
    CellRange, TableCellPos, TableSelectionState, format_grid_selection_for_clipboard,
    selection_counts_for_ranges, summarize_grid_numbers,
};
use crate::theme;

const TABLE_ROW_HEIGHT: f32 = 26.0;
const INLINE_TABLE_MAX_BODY_HEIGHT: f32 = 360.0;
const ROW_INDEX_COL_WIDTH: f32 = 44.0;
const MAX_TABLE_COLUMNS: usize = 64;
const TABLE_SAMPLE_ROWS: usize = 100;

pub(crate) type TableModeCb = Rc<Box<dyn Fn(bool, &mut App)>>;

#[derive(Debug, Clone)]
pub(crate) enum ColumnAccess {
    Key(String),
    Index(usize),
}

#[derive(Debug, Clone)]
pub(crate) struct TableColumn {
    key: ColumnAccess,
    label: String,
    width: f32,
    grow_weight: f32,
    numeric: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct DetectedTable {
    columns: Vec<TableColumn>,
    row_count: usize,
}

impl DetectedTable {
    pub(crate) fn row_count(&self) -> usize {
        self.row_count
    }

    pub(crate) fn column_count(&self) -> usize {
        self.columns.len()
    }

    #[allow(dead_code)]
    pub(crate) fn columns(&self) -> &[TableColumn] {
        &self.columns
    }
}

/// 递归扫描 JSON 中的所有类表格子结构，路径格式与树形视图一致（如 `$/3`）。
pub(crate) fn detect_tabular_nodes(root: &Value) -> HashMap<String, Rc<DetectedTable>> {
    let mut out = HashMap::new();
    collect_tabular_nodes(root, "$", &mut out);
    out
}

fn collect_tabular_nodes(value: &Value, path: &str, out: &mut HashMap<String, Rc<DetectedTable>>) {
    match value {
        Value::Array(rows) => {
            if let Some(table) = detect_tabular_array(rows) {
                out.insert(path.to_string(), Rc::new(table));
                return;
            }
            for (idx, child) in rows.iter().enumerate() {
                collect_tabular_nodes(child, &format!("{path}/{idx}"), out);
            }
        }
        Value::Object(map) => {
            for (idx, (_, child)) in map.iter().enumerate() {
                collect_tabular_nodes(child, &format!("{path}/{idx}"), out);
            }
        }
        _ => {}
    }
}

/// 检测一个数组是否为「类表格」的整齐数据（至少 2 行）：对象数组（至少 80% 行字段一致）或等长二维数组。
pub(crate) fn detect_tabular_array(rows: &[Value]) -> Option<DetectedTable> {
    if rows.len() < 2 {
        return None;
    }

    if rows.iter().all(Value::is_object) {
        let first = rows.first()?.as_object()?;
        let first_keys = first.keys().cloned().collect::<Vec<_>>();
        if first_keys.is_empty() || first_keys.len() > MAX_TABLE_COLUMNS {
            return None;
        }
        let uniform_rows = rows
            .iter()
            .filter(|row| {
                let Some(map) = row.as_object() else {
                    return false;
                };
                map.len() == first_keys.len() && first_keys.iter().all(|key| map.contains_key(key))
            })
            .count();
        if uniform_rows * 5 < rows.len() * 4 {
            return None;
        }

        let mut labels = first_keys;
        let mut seen = labels.iter().cloned().collect::<HashSet<_>>();
        for row in rows.iter().skip(1) {
            let Some(map) = row.as_object() else {
                continue;
            };
            for key in map.keys() {
                if seen.insert(key.clone()) {
                    labels.push(key.clone());
                    if labels.len() > MAX_TABLE_COLUMNS {
                        return None;
                    }
                }
            }
        }
        let access = labels
            .iter()
            .cloned()
            .map(ColumnAccess::Key)
            .collect::<Vec<_>>();
        let columns = build_columns(rows, access, labels);
        return Some(DetectedTable {
            columns,
            row_count: rows.len(),
        });
    }

    if rows.iter().all(Value::is_array) {
        let first = rows.first()?.as_array()?;
        if first.is_empty() || first.len() > MAX_TABLE_COLUMNS {
            return None;
        }
        let column_count = first.len();
        let same_len = rows
            .iter()
            .filter(|row| {
                row.as_array()
                    .is_some_and(|cells| cells.len() == column_count)
            })
            .count();
        if same_len * 5 < rows.len() * 4 {
            return None;
        }
        let labels = (0..column_count).map(|idx| idx.to_string()).collect();
        let access = (0..column_count).map(ColumnAccess::Index).collect();
        let columns = build_columns(rows, access, labels);
        return Some(DetectedTable {
            columns,
            row_count: rows.len(),
        });
    }

    None
}

fn is_numeric_string(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    let normalized = trimmed
        .strip_suffix('%')
        .unwrap_or(trimmed)
        .trim()
        .replace(',', "");
    if normalized.is_empty() {
        return false;
    }
    normalized.parse::<f64>().is_ok_and(f64::is_finite)
}

fn build_columns(
    rows: &[Value],
    access: Vec<ColumnAccess>,
    labels: Vec<String>,
) -> Vec<TableColumn> {
    let sample = &rows[..rows.len().min(TABLE_SAMPLE_ROWS)];
    access
        .into_iter()
        .zip(labels)
        .map(|(key, label)| {
            let mut max_units = display_units(&label).max(4);
            let mut numeric = true;
            let mut seen_non_null = false;
            for row in sample {
                let Some(cell) = cell_value(row, &key) else {
                    continue;
                };
                if cell.is_null() {
                    continue;
                }
                seen_non_null = true;
                let cell_is_num =
                    cell.is_number() || cell.as_str().is_some_and(is_numeric_string);
                if !cell_is_num {
                    numeric = false;
                }
                let (text, _) = format_table_cell(cell, cell_is_num);
                max_units = max_units.max(display_units(&text));
            }
            let numeric = numeric && seen_non_null;
            let natural_w = max_units as f32 * 7.6 + 24.0;
            let (width, grow_weight) = if numeric {
                let w = natural_w.clamp(68.0, 200.0);
                (w, (w * 0.45).max(16.0))
            } else if natural_w <= 96.0 {
                let w = natural_w.clamp(64.0, 96.0);
                (w, (w * 0.50).max(16.0))
            } else if natural_w <= 200.0 {
                // 日期时间戳、代码标识等中等定长文本适度增长，避免宽屏下挤压其他列
                let w = natural_w.clamp(96.0, 200.0);
                (w, w * 0.75)
            } else {
                let w = natural_w.clamp(160.0, 320.0);
                let pref = natural_w.clamp(200.0, 680.0);
                (w, pref + (pref - 200.0) * 0.85)
            };
            TableColumn {
                key,
                label,
                width,
                grow_weight,
                numeric,
            }
        })
        .collect()
}

fn cell_value<'a>(row: &'a Value, access: &ColumnAccess) -> Option<&'a Value> {
    match access {
        ColumnAccess::Key(key) => row.get(key.as_str()),
        ColumnAccess::Index(idx) => row.get(*idx),
    }
}

fn display_units(text: &str) -> usize {
    text.chars()
        .take(80)
        .map(|ch| if ch.is_ascii() { 1 } else { 2 })
        .sum()
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out = text.chars().take(max_chars).collect::<String>();
    out.push('…');
    out
}

fn format_table_cell(value: &Value, numeric_col: bool) -> (String, Hsla) {
    match value {
        Value::Null => ("-".to_string(), theme::text_muted()),
        Value::String(text) => {
            let color = if numeric_col && is_numeric_string(text) {
                theme::ma_sma20()
            } else {
                theme::text_primary()
            };
            (text.clone(), color)
        }
        Value::Number(number) => (number.to_string(), theme::ma_sma20()),
        Value::Bool(flag) => (flag.to_string(), theme::ma_sma10()),
        Value::Object(_) | Value::Array(_) => {
            let compact = serde_json::to_string(value).unwrap_or_else(|_| "...".to_string());
            (truncate_chars(&compact, 60), theme::text_muted())
        }
    }
}

fn parse_path_indices(path: &str) -> Vec<usize> {
    path.strip_prefix('$')
        .unwrap_or(path)
        .split('/')
        .filter(|segment| !segment.is_empty())
        .filter_map(|segment| segment.parse::<usize>().ok())
        .collect()
}

fn resolve_value_by_indices<'a>(root: &'a Value, indices: &[usize]) -> Option<&'a Value> {
    let mut current = root;
    for idx in indices {
        current = match current {
            Value::Array(items) => items.get(*idx)?,
            Value::Object(map) => map.iter().nth(*idx).map(|(_, value)| value)?,
            _ => return None,
        };
    }
    Some(current)
}

fn resolve_rows<'a>(root: &'a Value, indices: &[usize]) -> Option<&'a [Value]> {
    resolve_value_by_indices(root, indices)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
}

/// 渲染类表格子结构上方的模式切换栏：表格 <-> 可视化 JSON 树。
pub(crate) fn render_table_toggle_bar(
    base_id: &str,
    table: &Rc<DetectedTable>,
    tree_mode: bool,
    on_set_tree: TableModeCb,
) -> AnyElement {
    let toggle_id = format!("{base_id}-mode-toggle");
    let toggle_label = if tree_mode { "表格" } else { "树形 JSON" };
    let toggle_icon = if tree_mode {
        IconName::Table
    } else {
        IconName::ListTree
    };
    let next_tree = !tree_mode;

    div()
        .w_full()
        .min_w_0()
        .px_1()
        .pt(px(2.0))
        .pb(px(1.5))
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .min_w_0()
                .child(theme::icon_xs(IconName::Table, theme::accent_text()))
                .child(
                    div()
                        .min_w_0()
                        .font_family(theme::mono_font())
                        .text_xs()
                        .text_color(theme::text_muted())
                        .truncate()
                        .child(format!(
                            "{} 行 × {} 列",
                            table.row_count,
                            table.columns.len()
                        )),
                ),
        )
        .child(
            div()
                .id(toggle_id)
                .flex_shrink_0()
                .whitespace_nowrap()
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .py(px(3.0))
                .rounded_md()
                .cursor_pointer()
                .bg(theme::button_surface())
                .border_1()
                .border_color(theme::border_subtle())
                .hover(|s| s.bg(theme::button_surface_hover()))
                .active(|s| s.bg(theme::button_surface_active()))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text_secondary())
                .on_click(move |_, _, cx| on_set_tree(next_tree, cx))
                .child(
                    theme::icon_xs(toggle_icon, theme::text_muted()),
                )
                .child(toggle_label),
        )
        .into_any_element()
}

fn table_total_min_width(columns: &[TableColumn]) -> f32 {
    ROW_INDEX_COL_WIDTH + columns.iter().map(|column| column.width).sum::<f32>()
}

fn json_table_id(base_id: &str, node_path: &str, table: &DetectedTable) -> u64 {
    let mut hasher = DefaultHasher::new();
    "json-table".hash(&mut hasher);
    base_id.hash(&mut hasher);
    node_path.hash(&mut hasher);
    table.row_count.hash(&mut hasher);
    table.columns.len().hash(&mut hasher);
    for col in &table.columns {
        col.label.hash(&mut hasher);
    }
    hasher.finish()
}

/// 读取统一坐标系下的 JSON 表格文本：`row = 0` 为表头列名，`row >= 1` 为数据行。
fn json_grid_cell_text(
    rows: Option<&[Value]>,
    columns: &[TableColumn],
    row: usize,
    col: usize,
) -> String {
    let Some(column) = columns.get(col) else {
        return String::new();
    };
    if row == 0 {
        return column.label.clone();
    }
    let Some(row_value) = rows.and_then(|rs| rs.get(row - 1)) else {
        return "-".to_string();
    };
    cell_value(row_value, &column.key)
        .map(|v| format_table_cell(v, column.numeric).0)
        .unwrap_or_else(|| "-".to_string())
}

fn copy_json_ranges_to_clipboard(
    state: &Entity<TableSelectionState>,
    root: &Rc<Value>,
    indices: &[usize],
    columns: &[TableColumn],
    total_rows: usize,
    cx: &mut App,
) {
    let ranges = state.read(cx).ranges.clone();
    let rows = resolve_rows(root, indices);
    let col_count = columns.len();
    let tsv = format_grid_selection_for_clipboard(total_rows, col_count, &ranges, |r, c| {
        json_grid_cell_text(rows, columns, r, c)
    });
    if tsv.is_empty() {
        return;
    }
    let cell_count = selection_counts_for_ranges(&ranges, total_rows, col_count).2;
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

enum JsonTableLayoutMode {
    FullHeight {
        y_scroll_handle: UniformListScrollHandle,
    },
    Inline,
}

struct JsonTableElement {
    base_id: String,
    table_id: u64,
    root: Rc<Value>,
    indices: Rc<Vec<usize>>,
    table: Rc<DetectedTable>,
    x_scroll_handle: ScrollHandle,
    mode: JsonTableLayoutMode,
}

impl IntoElement for JsonTableElement {
    type Element = ViewElement<Self>;

    fn into_element(self) -> Self::Element {
        ViewElement::new(self)
    }
}

impl RenderOnce for JsonTableElement {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let table_id = self.table_id;
        let col_count = self.table.columns.len();
        let data_row_count = self.table.row_count;
        let total_rows = data_row_count + 1;
        if col_count == 0 {
            return div().into_any_element();
        }

        let is_full_height = matches!(self.mode, JsonTableLayoutMode::FullHeight { .. });
        let y_scroll_handle = match &self.mode {
            JsonTableLayoutMode::FullHeight { y_scroll_handle } => y_scroll_handle.clone(),
            JsonTableLayoutMode::Inline => window
                .use_keyed_state(("json-tbl-y", table_id), cx, |_, _| {
                    UniformListScrollHandle::new()
                })
                .read(cx)
                .clone(),
        };

        let sel_state = window.use_keyed_state(("json-tbl-sel", table_id), cx, |_, cx| {
            TableSelectionState::new(cx)
        });

        let (focus_handle, clamped_ranges, active_cell, copied_feedback) = {
            let s = sel_state.read(cx);
            (
                s.focus_handle.clone(),
                s.clamped_ranges(total_rows, col_count),
                s.active_cell.map(|p| TableCellPos {
                    row: p.row.min(total_rows - 1),
                    col: p.col.min(col_count - 1),
                }),
                s.copied_feedback.clone(),
            )
        };
        let has_selection = !clamped_ranges.is_empty();
        let total_min_width = table_total_min_width(&self.table.columns);

        let header_row = render_table_header_row(
            table_id,
            &self.table.columns,
            total_min_width,
            total_rows,
            &sel_state,
            &focus_handle,
            &clamped_ranges,
            active_cell,
        );

        let rows_root = self.root.clone();
        let rows_indices = self.indices.clone();
        let rows_table = self.table.clone();
        let rows_base_id = self.base_id.clone();
        let rows_sel_state = sel_state.clone();
        let rows_focus = focus_handle.clone();
        let rows = uniform_list(
            if is_full_height {
                format!("{}-full-table-body", self.base_id)
            } else {
                format!("{}-table-body", self.base_id)
            },
            data_row_count,
            move |range, _window, cx| {
                let Some(rows) = resolve_rows(&rows_root, &rows_indices) else {
                    return Vec::new();
                };
                let (clamped, active) = {
                    let s = rows_sel_state.read(cx);
                    (
                        s.clamped_ranges(total_rows, col_count),
                        s.active_cell.map(|p| TableCellPos {
                            row: p.row.min(total_rows - 1),
                            col: p.col.min(col_count - 1),
                        }),
                    )
                };
                range
                    .filter_map(|idx| {
                        rows.get(idx).map(|row| {
                            render_table_row(
                                table_id,
                                idx,
                                row,
                                &rows_table.columns,
                                total_min_width,
                                total_rows,
                                &rows_base_id,
                                &rows_sel_state,
                                &rows_focus,
                                &clamped,
                                active,
                            )
                        })
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&y_scroll_handle);

        let table_viewport = if is_full_height {
            div()
                .relative()
                .flex_1()
                .w_full()
                .h_full()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .child(
                    div()
                        .id(format!("{}-full-table-x", self.base_id))
                        .size_full()
                        .overflow_x_scroll()
                        .lock_scroll_axis()
                        .track_scroll(&self.x_scroll_handle)
                        .child(
                            div()
                                .min_w(px(total_min_width))
                                .w_full()
                                .h_full()
                                .min_h_0()
                                .flex()
                                .flex_col()
                                .child(header_row)
                                .child(
                                    div()
                                        .relative()
                                        .flex_1()
                                        .w_full()
                                        .min_h_0()
                                        .overflow_hidden()
                                        .pb(px(theme::SCROLLBAR_GUTTER_PX))
                                        .child(rows.size_full()),
                                ),
                        ),
                )
                .horizontal_scrollbar(&self.x_scroll_handle)
                .vertical_scrollbar(&y_scroll_handle)
                .into_any_element()
        } else {
            let body_height = (data_row_count as f32 * TABLE_ROW_HEIGHT)
                .clamp(TABLE_ROW_HEIGHT, INLINE_TABLE_MAX_BODY_HEIGHT);
            let total_height = 28.0 + body_height + theme::SCROLLBAR_GUTTER_PX;
            div()
                .relative()
                .w_full()
                .h(px(total_height))
                .min_w_0()
                .flex_shrink_0()
                .bg(theme::bg_root())
                .border_1()
                .border_color(theme::border_subtle())
                .overflow_hidden()
                .child(
                    div()
                        .id(format!("{}-table-x", self.base_id))
                        .size_full()
                        .overflow_x_scroll()
                        .lock_scroll_axis()
                        .track_scroll(&self.x_scroll_handle)
                        .child(
                            div()
                                .min_w(px(total_min_width))
                                .w_full()
                                .flex()
                                .flex_col()
                                .pb(px(theme::SCROLLBAR_GUTTER_PX))
                                .child(header_row)
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(body_height))
                                        .flex()
                                        .flex_col()
                                        .overflow_hidden()
                                        .child(rows.size_full()),
                                ),
                        ),
                )
                .horizontal_scrollbar(&self.x_scroll_handle)
                .into_any_element()
        };

        let status_bar = if has_selection || copied_feedback.is_some() {
            let (sel_row_cnt, sel_col_cnt, cell_count) =
                sel_state.read(cx).selection_counts(total_rows, col_count);
            let resolved = resolve_rows(&self.root, &self.indices);
            let summary_text = has_selection
                .then(|| {
                    summarize_grid_numbers(total_rows, col_count, &clamped_ranges, |r, c| {
                        json_grid_cell_text(resolved, &self.table.columns, r, c)
                    })
                })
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
                    left_info = left_info.child(div().text_color(theme::accent_text()).child(summary));
                }
            }
            if let Some(feedback) = copied_feedback {
                left_info =
                    left_info.child(div().text_color(theme::status_ok()).child(feedback));
            }

            let state_btn_all = sel_state.clone();
            let state_btn_copy = sel_state.clone();
            let state_btn_clear = sel_state.clone();
            let focus_btn_all = focus_handle.clone();
            let focus_btn_copy = focus_handle.clone();
            let copy_root = self.root.clone();
            let copy_indices = self.indices.clone();
            let copy_columns = self.table.columns.clone();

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

            let mut actions = div().flex_shrink_0().flex().items_center().gap_1p5();
            if has_selection {
                actions = actions
                    .child(make_bar_btn("jtbl-btn-all", "全选").on_mouse_down(
                        MouseButton::Left,
                        move |_, window, cx| {
                            GlobalState::suppress_text_selection(cx);
                            window.focus(&focus_btn_all, cx);
                            cx.stop_propagation();
                            state_btn_all.update(cx, |s, cx| {
                                s.select_all(total_rows, col_count);
                                cx.notify();
                            });
                        },
                    ))
                    .child(make_bar_btn("jtbl-btn-copy", "复制").on_mouse_down(
                        MouseButton::Left,
                        move |_, window, cx| {
                            GlobalState::suppress_text_selection(cx);
                            window.focus(&focus_btn_copy, cx);
                            cx.stop_propagation();
                            copy_json_ranges_to_clipboard(
                                &state_btn_copy,
                                &copy_root,
                                &copy_indices,
                                &copy_columns,
                                total_rows,
                                cx,
                            );
                        },
                    ))
                    .child(make_bar_btn("jtbl-btn-clear", "清除").on_mouse_down(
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

            Some(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .min_w_0()
                    .px_2p5()
                    .py_1()
                    .when(is_full_height, |el| {
                        let inner_r =
                            theme::concentric_inner_radius_px(theme::RADIUS_ROW_PX, 1.0);
                        el.rounded_b(px(inner_r))
                            .border_t_1()
                            .border_color(theme::border_subtle())
                    })
                    .when(!is_full_height, |el| {
                        el.mt_1()
                            .rounded_md()
                            .border_1()
                            .border_color(theme::border_subtle())
                    })
                    .bg(theme::bg_elevated())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(left_info)
                    .child(actions),
            )
        } else {
            None
        };

        let state_up = sel_state.clone();
        let state_up_out = sel_state.clone();
        let state_down_out = sel_state.clone();
        let state_copy = sel_state.clone();
        let state_sel_all = sel_state.clone();
        let state_key = sel_state.clone();
        let key_y_scroll = y_scroll_handle.clone();
        let copy_root = self.root.clone();
        let copy_indices = self.indices.clone();
        let copy_columns = self.table.columns.clone();

        let mut wrapper = div()
            .id(("json-tbl-root", table_id))
            .key_context("TextView")
            .track_focus(&focus_handle)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .when(is_full_height, |el| {
                el.flex_1().h_full().min_h_0().overflow_hidden()
            })
            .when(!is_full_height, |el| el.px_1().pb(px(2.0)))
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
                copy_json_ranges_to_clipboard(
                    &state_copy,
                    &copy_root,
                    &copy_indices,
                    &copy_columns,
                    total_rows,
                    cx,
                );
            })
            .on_action(move |_: &input::SelectAll, _, cx| {
                state_sel_all.update(cx, |s, cx| {
                    s.select_all(total_rows, col_count);
                    cx.notify();
                });
            })
            .on_key_down(move |ev: &KeyDownEvent, _, cx| {
                if !state_key.read(cx).has_selection() {
                    return;
                }
                let key = ev.keystroke.key.as_str();
                let shift = ev.keystroke.modifiers.shift;
                let mut scroll_target: Option<usize> = None;
                let handled = match key {
                    "up" => {
                        state_key.update(cx, |s, cx| {
                            if s.move_active(-1, 0, shift, total_rows, col_count) {
                                scroll_target = s.active_cell.map(|p| p.row);
                                cx.notify();
                            }
                        });
                        true
                    }
                    "down" => {
                        state_key.update(cx, |s, cx| {
                            if s.move_active(1, 0, shift, total_rows, col_count) {
                                scroll_target = s.active_cell.map(|p| p.row);
                                cx.notify();
                            }
                        });
                        true
                    }
                    "left" => {
                        state_key.update(cx, |s, cx| {
                            if s.move_active(0, -1, shift, total_rows, col_count) {
                                scroll_target = s.active_cell.map(|p| p.row);
                                cx.notify();
                            }
                        });
                        true
                    }
                    "right" => {
                        state_key.update(cx, |s, cx| {
                            if s.move_active(0, 1, shift, total_rows, col_count) {
                                scroll_target = s.active_cell.map(|p| p.row);
                                cx.notify();
                            }
                        });
                        true
                    }
                    "tab" => {
                        state_key.update(cx, |s, cx| {
                            if s.move_tab(shift, total_rows, col_count) {
                                scroll_target = s.active_cell.map(|p| p.row);
                                cx.notify();
                            }
                        });
                        true
                    }
                    "escape" => {
                        state_key.update(cx, |s, cx| {
                            if s.clear() {
                                cx.notify();
                            }
                        });
                        true
                    }
                    _ => false,
                };
                if handled {
                    if let Some(logical_row) = scroll_target
                        && logical_row >= 1
                    {
                        key_y_scroll.scroll_to_item(logical_row - 1, ScrollStrategy::Nearest);
                    }
                    cx.stop_propagation();
                }
            })
            .child(table_viewport);

        if let Some(bar) = status_bar {
            wrapper = wrapper.child(bar);
        }
        wrapper.into_any_element()
    }
}

/// 顶层全高表格渲染：表头吸顶、表体通过 `uniform_list` 撑满剩余高度并在内部虚拟化垂直滚动，
/// 同时支持类 Excel 单元格选择、整行选择、键盘导航与 TSV 复制。
pub(crate) fn render_full_height_table_body(
    base_id: &str,
    root: &Rc<Value>,
    node_path: &str,
    table: &Rc<DetectedTable>,
    x_scroll_handle: &ScrollHandle,
    y_scroll_handle: &UniformListScrollHandle,
) -> AnyElement {
    let table_id = json_table_id(base_id, node_path, table);
    JsonTableElement {
        base_id: base_id.to_string(),
        table_id,
        root: root.clone(),
        indices: Rc::new(parse_path_indices(node_path)),
        table: table.clone(),
        x_scroll_handle: x_scroll_handle.clone(),
        mode: JsonTableLayoutMode::FullHeight {
            y_scroll_handle: y_scroll_handle.clone(),
        },
    }
    .into_any_element()
}

/// 使用 `uniform_list` 虚拟化渲染内嵌表格，仅绘制可视行以保持滚动流畅，
/// 同时支持类 Excel 单元格选择、整行选择、键盘导航与 TSV 复制。
pub(crate) fn render_inline_table_body(
    base_id: &str,
    root: &Rc<Value>,
    node_path: &str,
    table: &Rc<DetectedTable>,
    x_scroll_handle: &ScrollHandle,
) -> AnyElement {
    let table_id = json_table_id(base_id, node_path, table);
    JsonTableElement {
        base_id: base_id.to_string(),
        table_id,
        root: root.clone(),
        indices: Rc::new(parse_path_indices(node_path)),
        table: table.clone(),
        x_scroll_handle: x_scroll_handle.clone(),
        mode: JsonTableLayoutMode::Inline,
    }
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_table_header_row(
    table_id: u64,
    columns: &[TableColumn],
    total_min_width: f32,
    total_rows: usize,
    sel_state: &Entity<TableSelectionState>,
    focus_handle: &gpui_kit::FocusHandle,
    clamped_ranges: &[CellRange],
    active_cell: Option<TableCellPos>,
) -> AnyElement {
    let col_count = columns.len();
    let is_selected = |r: usize, c: usize| clamped_ranges.iter().any(|rg| rg.contains(r, c));
    let has_multi_cell_range = clamped_ranges.iter().any(|rg| rg.anchor != rg.end);

    let state_all = sel_state.clone();
    let focus_all = focus_handle.clone();
    let corner_el = div()
        .id(("jtbl-corner", table_id))
        .w(px(ROW_INDEX_COL_WIDTH))
        .h_full()
        .flex_shrink_0()
        .px_2()
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_end()
        .font_family(theme::mono_font())
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text_muted())
        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
        .active(|s| s.bg(theme::bg_active_tab()))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            GlobalState::suppress_text_selection(cx);
            TextSelection::clear(window, cx);
            window.focus(&focus_all, cx);
            cx.stop_propagation();
            state_all.update(cx, |s, cx| {
                s.select_all(total_rows, col_count);
                cx.notify();
            });
        })
        .child("#");

    let mut row = div()
        .w_full()
        .min_w(px(total_min_width))
        .h(px(28.0))
        .flex_shrink_0()
        .flex()
        .items_stretch()
        .bg(theme::bg_elevated())
        .border_b_1()
        .border_color(theme::border_subtle())
        .child(corner_el);

    for (col_idx, column) in columns.iter().enumerate() {
        let pos = TableCellPos {
            row: 0,
            col: col_idx,
        };
        let selected = is_selected(0, col_idx);
        let is_active = active_cell == Some(pos);
        let sel_top = selected;
        let sel_bottom = selected && (total_rows <= 1 || !is_selected(1, col_idx));
        let sel_left = selected && (col_idx == 0 || !is_selected(0, col_idx - 1));
        let sel_right = selected && (col_idx + 1 == col_count || !is_selected(0, col_idx + 1));

        let mut cell = div()
            .id(("jtbl-cell", table_id ^ (col_idx as u64)))
            .relative()
            .h_full()
            .cursor(CursorStyle::Crosshair)
            .flex_basis(px(column.width))
            .flex_grow(column.grow_weight)
            .flex_shrink_0()
            .min_w(px(column.width))
            .overflow_hidden()
            .px_2()
            .flex()
            .items_center()
            .font_family(theme::mono_font())
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::text_secondary())
            .whitespace_nowrap()
            .when(column.numeric, |el| el.justify_end().text_right());

        if selected {
            cell = cell.bg(if is_active && has_multi_cell_range {
                theme::bg_active_tab()
            } else {
                theme::accent_bg()
            });
        } else {
            cell = cell.hover(|s| s.bg(theme::bg_hover()));
        }

        let state_down = sel_state.clone();
        let focus_down = focus_handle.clone();
        let dbl_text = column.label.clone();
        cell = cell.on_mouse_down(MouseButton::Left, move |ev, window, cx| {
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
                cx.write_to_clipboard(ClipboardItem::new_string(dbl_text.clone()));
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
        cell = cell.on_mouse_move(move |ev, _, cx| {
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

        cell = cell.child(div().min_w_0().truncate().child(column.label.clone()));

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
            cell = cell.child(ring);
        }

        row = row.child(cell);
    }
    row.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_table_row(
    table_id: u64,
    idx: usize,
    row_value: &Value,
    columns: &[TableColumn],
    total_min_width: f32,
    total_rows: usize,
    base_id: &str,
    sel_state: &Entity<TableSelectionState>,
    focus_handle: &gpui_kit::FocusHandle,
    clamped_ranges: &[CellRange],
    active_cell: Option<TableCellPos>,
) -> AnyElement {
    let logical_row = idx + 1;
    let col_count = columns.len();
    let is_selected = |r: usize, c: usize| clamped_ranges.iter().any(|rg| rg.contains(r, c));
    let has_multi_cell_range = clamped_ranges.iter().any(|rg| rg.anchor != rg.end);
    let whole_row_selected = col_count > 0 && (0..col_count).all(|c| is_selected(logical_row, c));

    let state_row_down = sel_state.clone();
    let focus_row_down = focus_handle.clone();
    let state_row_move = sel_state.clone();
    let row_index_el = div()
        .id(("jtbl-ridx", table_id ^ ((logical_row as u64) << 16)))
        .w(px(ROW_INDEX_COL_WIDTH))
        .h_full()
        .flex_shrink_0()
        .px_2()
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_end()
        .font_family(theme::mono_font())
        .text_xs()
        .text_color(if whole_row_selected {
            theme::accent_text()
        } else {
            theme::text_muted()
        })
        .when(whole_row_selected, |el| {
            el.bg(theme::accent_bg()).font_weight(FontWeight::SEMIBOLD)
        })
        .when(!whole_row_selected, |el| {
            el.hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
                .active(|s| s.bg(theme::bg_active_tab()))
        })
        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
            GlobalState::suppress_text_selection(cx);
            TextSelection::clear(window, cx);
            window.focus(&focus_row_down, cx);
            cx.stop_propagation();
            let shift = ev.modifiers.shift;
            state_row_down.update(cx, |s, cx| {
                if shift {
                    s.extend_row_shift(logical_row, col_count);
                } else {
                    s.select_row(logical_row, col_count);
                }
                cx.notify();
            });
        })
        .on_mouse_move(move |ev, _, cx| {
            let (dragging, row_drag) = {
                let s = state_row_move.read(cx);
                (s.is_dragging, s.is_row_dragging)
            };
            if !dragging || !row_drag {
                return;
            }
            if ev.pressed_button != Some(MouseButton::Left) {
                state_row_move.update(cx, |s, cx| {
                    if s.end_drag() {
                        cx.notify();
                    }
                });
                return;
            }
            state_row_move.update(cx, |s, cx| {
                if s.drag_row_to(logical_row, col_count) {
                    cx.notify();
                }
            });
        })
        .child(format!("{}", idx + 1));

    let mut row = div()
        .id(format!("{base_id}-trow-{idx}"))
        .w_full()
        .min_w(px(total_min_width))
        .h(px(TABLE_ROW_HEIGHT))
        .flex()
        .items_stretch()
        .bg(if idx.is_multiple_of(2) {
            theme::bg_root()
        } else {
            theme::bg_surface()
        })
        .border_b_1()
        .border_color(theme::border_subtle())
        .child(row_index_el);

    for (col_idx, column) in columns.iter().enumerate() {
        let (text, color) = cell_value(row_value, &column.key)
            .map(|v| format_table_cell(v, column.numeric))
            .unwrap_or_else(|| ("-".to_string(), theme::text_muted()));

        let pos = TableCellPos {
            row: logical_row,
            col: col_idx,
        };
        let selected = is_selected(logical_row, col_idx);
        let is_active = active_cell == Some(pos);
        let sel_top = selected && !is_selected(logical_row - 1, col_idx);
        let sel_bottom =
            selected && (logical_row + 1 == total_rows || !is_selected(logical_row + 1, col_idx));
        let sel_left = selected && (col_idx == 0 || !is_selected(logical_row, col_idx - 1));
        let sel_right =
            selected && (col_idx + 1 == col_count || !is_selected(logical_row, col_idx + 1));

        let mut cell = div()
            .id(("jtbl-cell", table_id ^ ((logical_row as u64) << 16) ^ (col_idx as u64)))
            .relative()
            .h_full()
            .cursor(CursorStyle::Crosshair)
            .flex_basis(px(column.width))
            .flex_grow(column.grow_weight)
            .flex_shrink_0()
            .min_w(px(column.width))
            .overflow_hidden()
            .px_2()
            .flex()
            .items_center()
            .font_family(theme::mono_font())
            .text_xs()
            .text_color(color)
            .whitespace_nowrap()
            .when(column.numeric, |el| el.justify_end().text_right());

        if selected {
            cell = cell.bg(if is_active && has_multi_cell_range {
                theme::bg_active_tab()
            } else {
                theme::accent_bg()
            });
        } else {
            cell = cell.hover(|s| s.bg(theme::bg_hover()));
        }

        let state_down = sel_state.clone();
        let focus_down = focus_handle.clone();
        let dbl_text = text.clone();
        cell = cell.on_mouse_down(MouseButton::Left, move |ev, window, cx| {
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
                cx.write_to_clipboard(ClipboardItem::new_string(dbl_text.clone()));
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
        cell = cell.on_mouse_move(move |ev, _, cx| {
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

        cell = cell.child(div().min_w_0().truncate().child(text));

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
            cell = cell.child(ring);
        }

        row = row.child(cell);
    }
    row.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_uniform_object_array() {
        let value: Value = serde_json::from_str(
            r#"[
                {"date": "2026-12-24", "close": 43.68, "volume": null},
                {"date": "2026-12-25", "close": 43.8, "volume": 10}
            ]"#,
        )
        .unwrap();
        let rows = value.as_array().unwrap();
        let table = detect_tabular_array(rows).expect("should detect table");
        assert_eq!(table.row_count, 2);
        let labels = table
            .columns
            .iter()
            .map(|column| column.label.as_str())
            .collect::<Vec<_>>();
        assert_eq!(labels, vec!["date", "close", "volume"]);
        let close = table
            .columns
            .iter()
            .find(|column| column.label == "close")
            .unwrap();
        assert!(close.numeric);
        let date = table
            .columns
            .iter()
            .find(|column| column.label == "date")
            .unwrap();
        assert!(!date.numeric);
    }

    #[test]
    fn rejects_non_uniform_object_arrays() {
        let value: Value =
            serde_json::from_str(r#"[{"a": 1}, {"a": 2, "b": 3}, {"c": 4}, {"d": 5}]"#).unwrap();
        let rows = value.as_array().unwrap();
        assert!(detect_tabular_array(rows).is_none());
    }

    #[test]
    fn rejects_single_row_arrays_and_accepts_two_rows() {
        let one_obj: Value =
            serde_json::from_str(r#"[{"symbol": "AAPL", "price": 225.1}]"#).unwrap();
        assert!(detect_tabular_array(one_obj.as_array().unwrap()).is_none());

        let one_row: Value = serde_json::from_str(r#"[[1, 2, 3]]"#).unwrap();
        assert!(detect_tabular_array(one_row.as_array().unwrap()).is_none());

        let two_objs: Value = serde_json::from_str(
            r#"[{"symbol": "AAPL", "price": 225.1}, {"symbol": "MSFT", "price": 412.5}]"#,
        )
        .unwrap();
        let table = detect_tabular_array(two_objs.as_array().unwrap())
            .expect("two-row object array should detect table");
        assert_eq!(table.row_count, 2);
    }

    #[test]
    fn detects_array_of_equal_length_rows() {
        let value: Value = serde_json::from_str(r#"[[1, 2], [3, 4]]"#).unwrap();
        let rows = value.as_array().unwrap();
        let table = detect_tabular_array(rows).expect("should detect table");
        assert_eq!(table.columns.len(), 2);
        assert_eq!(table.columns[0].label, "0");
        assert_eq!(table.columns[1].label, "1");
        assert!(table.columns[0].numeric);
    }

    #[test]
    fn detects_nested_tabular_nodes_with_tree_paths() {
        let value: Value = serde_json::from_str(
            r#"{
                "symbol": "600036.SS",
                "row_count": 2,
                "candles": [
                    {"date": "2026-12-24", "close": 43.68},
                    {"date": "2026-12-25", "close": 43.8}
                ]
            }"#,
        )
        .unwrap();
        let nodes = detect_tabular_nodes(&value);
        assert!(!nodes.contains_key("$"));
        let table = nodes.get("$/2").expect("candles table at index path");
        assert_eq!(table.row_count, 2);
        assert_eq!(table.columns.len(), 2);

        let rows = resolve_rows(&value, &parse_path_indices("$/2")).expect("resolve rows");
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn recognizes_decimal_numeric_strings_but_not_timestamps() {
        assert!(is_numeric_string("43.7"));
        assert!(is_numeric_string("-0.04"));
        assert!(is_numeric_string("1,234.56"));
        assert!(is_numeric_string("1.17%"));
        assert!(!is_numeric_string("2026-11-16"));
        assert!(!is_numeric_string("2026-12-23 14:00:00"));
        assert!(!is_numeric_string("-"));

        let value: Value = serde_json::from_str(
            r#"[
                {"date": "2026-12-23 14:00:00", "open": "43.7", "change": "-0.04", "volume": 1655000},
                {"date": "2026-12-23 14:05:00", "open": "43.72", "change": null, "volume": 1297750}
            ]"#,
        )
        .unwrap();
        let table = detect_tabular_array(value.as_array().unwrap()).unwrap();
        let col = |name: &str| table.columns.iter().find(|c| c.label == name).unwrap();
        assert!(!col("date").numeric);
        assert!(col("open").numeric);
        assert!(col("change").numeric);
        assert!(col("volume").numeric);
        assert_eq!(format_table_cell(&Value::String("43.7".into()), true).1, theme::ma_sma20());
        assert_eq!(format_table_cell(&Value::String("2026-12-23 14:00:00".into()), false).1, theme::text_primary());
    }

    #[test]
    fn column_widths_and_grow_weights_differ_by_content_length() {
        let value: Value = serde_json::from_str(
            r#"[
                {"id": 1, "ratio": 0.15, "description": "这是一段非常详细的业务口径与会计科目补充说明文本"},
                {"id": 2, "ratio": 0.28, "description": "另一段较长的业务说明"}
            ]"#,
        )
        .unwrap();
        let table = detect_tabular_array(value.as_array().unwrap()).unwrap();
        let id_col = table.columns.iter().find(|c| c.label == "id").unwrap();
        let desc_col = table
            .columns
            .iter()
            .find(|c| c.label == "description")
            .unwrap();
        assert!(desc_col.width > id_col.width * 2.5);
        assert!(desc_col.grow_weight > id_col.grow_weight * 5.0);
    }

    #[test]
    fn json_grid_cell_text_tsv_copy_and_numeric_summary_work() {
        let value: Value = serde_json::from_str(
            r#"[
                {"date": "2026-12-25 09:45:00", "open": 43.97, "close": 43.91, "note": null},
                {"date": "2026-12-25 09:50:00", "open": 43.91, "close": 43.97, "note": "ok"}
            ]"#,
        )
        .unwrap();
        let rows = value.as_array().unwrap();
        let table = detect_tabular_array(rows).unwrap();
        let total_rows = table.row_count + 1;
        let col_count = table.columns.len();

        assert_eq!(json_grid_cell_text(Some(rows), &table.columns, 0, 0), "date");
        assert_eq!(
            json_grid_cell_text(Some(rows), &table.columns, 1, 0),
            "2026-12-25 09:45:00"
        );
        assert_eq!(json_grid_cell_text(Some(rows), &table.columns, 1, 3), "-");
        assert_eq!(json_grid_cell_text(Some(rows), &table.columns, 2, 3), "ok");

        // 带表头的矩形选区 TSV 导出
        let header_and_data = [CellRange {
            anchor: TableCellPos { row: 0, col: 0 },
            end: TableCellPos { row: 2, col: 2 },
        }];
        let tsv = format_grid_selection_for_clipboard(
            total_rows,
            col_count,
            &header_and_data,
            |r, c| json_grid_cell_text(Some(rows), &table.columns, r, c),
        );
        assert_eq!(
            tsv,
            "date\topen\tclose\n2026-12-25 09:45:00\t43.97\t43.91\n2026-12-25 09:50:00\t43.91\t43.97"
        );

        // 单格复制
        let single = [CellRange::single(TableCellPos { row: 1, col: 1 })];
        assert_eq!(
            format_grid_selection_for_clipboard(total_rows, col_count, &single, |r, c| {
                json_grid_cell_text(Some(rows), &table.columns, r, c)
            }),
            "43.97"
        );

        // 整行选择 TSV
        let whole_row = [CellRange {
            anchor: TableCellPos { row: 1, col: 0 },
            end: TableCellPos {
                row: 1,
                col: col_count - 1,
            },
        }];
        assert_eq!(
            format_grid_selection_for_clipboard(total_rows, col_count, &whole_row, |r, c| {
                json_grid_cell_text(Some(rows), &table.columns, r, c)
            }),
            "2026-12-25 09:45:00\t43.97\t43.91\t-"
        );

        // 数值选区汇总
        let nums = [CellRange {
            anchor: TableCellPos { row: 1, col: 1 },
            end: TableCellPos { row: 2, col: 2 },
        }];
        let summary = summarize_grid_numbers(total_rows, col_count, &nums, |r, c| {
            json_grid_cell_text(Some(rows), &table.columns, r, c)
        })
        .unwrap();
        assert_eq!(summary.count, 4);
        assert!((summary.sum - 175.76).abs() < 1e-6);
        assert!((summary.avg - 43.94).abs() < 1e-6);
    }

    #[test]
    fn timestamp_column_does_not_overgrow_compared_to_long_text_column() {
        let value: Value = serde_json::from_str(
            r#"[
                {"date": "2026-12-25 09:45:00", "open": 43.97, "summary": "这是一段较长的业务分析说明文本用于验证列宽比例分配合理性"},
                {"date": "2026-12-25 10:00:00", "open": 44.12, "summary": "第二行对照数据同样包含较长说明文本以满足表格两行识别门槛"}
            ]"#,
        )
        .unwrap();
        let table = detect_tabular_array(value.as_array().unwrap()).unwrap();
        let date_col = table.columns.iter().find(|c| c.label == "date").unwrap();
        let open_col = table.columns.iter().find(|c| c.label == "open").unwrap();
        let summary_col = table.columns.iter().find(|c| c.label == "summary").unwrap();

        assert!(date_col.width > open_col.width);
        assert!(summary_col.width > date_col.width);
        assert!(summary_col.grow_weight > date_col.grow_weight * 3.0);
    }
}
