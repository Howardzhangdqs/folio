use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::{
    AnyElement, App, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    ScrollHandle, StatefulInteractiveElement, Styled, UniformListScrollHandle, div, px,
};
use serde_json::Value;

use crate::theme;

use super::json_table::{
    DetectedTable, TableModeCb, detect_tabular_nodes, render_full_height_table_body,
    render_inline_table_body, render_table_toggle_bar,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonViewMode {
    Table,
    Tree,
    Raw,
}

#[derive(Debug, Clone)]
pub enum JsonViewAction {
    SetMode(JsonViewMode),
    SelectTable(String),
    ToggleFormat,
    ToggleNode { path: String, expanded: bool },
    SetTableTree { path: String, tree: bool },
    ExpandAll,
    CollapseAll,
}

pub type JsonActionCb = Rc<Box<dyn Fn(JsonViewAction, &mut App)>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExpandPolicy {
    Smart,
    ExpandAll,
    CollapseAll,
}

/// 有序的类表格子结构条目：`(节点路径, 展示名, 检测到的表结构)`。
pub type TableEntry = (String, String, Rc<DetectedTable>);

#[derive(Clone)]
struct JsonCache {
    artifact_id: String,
    value: Rc<Value>,
    tables: Rc<HashMap<String, Rc<DetectedTable>>>,
    table_entries: Rc<Vec<TableEntry>>,
}

/// 已解析的 JSON 与自动检测到的类表格子结构，供查看器渲染和虚拟化列表复用。
pub struct PreparedJson {
    value: Rc<Value>,
    tables: Rc<HashMap<String, Rc<DetectedTable>>>,
    table_entries: Rc<Vec<TableEntry>>,
}

/// 可视化 JSON 查看器的本地状态：视图模式、选中主表、原始文本格式化开关，以及树节点展开覆盖。
#[derive(Clone)]
pub struct JsonViewState {
    mode_override: Option<JsonViewMode>,
    selected_table_path: Option<String>,
    pretty: bool,
    policy: ExpandPolicy,
    overrides: HashMap<String, bool>,
    table_tree: HashSet<String>,
    table_x_scroll: ScrollHandle,
    table_y_scroll: UniformListScrollHandle,
    inline_table_x_scrolls: RefCell<HashMap<String, ScrollHandle>>,
    cache: RefCell<Option<JsonCache>>,
}

impl Default for JsonViewState {
    fn default() -> Self {
        Self {
            mode_override: None,
            selected_table_path: None,
            pretty: true,
            policy: ExpandPolicy::Smart,
            overrides: HashMap::new(),
            table_tree: HashSet::new(),
            table_x_scroll: ScrollHandle::default(),
            table_y_scroll: UniformListScrollHandle::new(),
            inline_table_x_scrolls: RefCell::new(HashMap::new()),
            cache: RefCell::new(None),
        }
    }
}

impl JsonViewState {
    /// 缓存解析结果与表格检测结果，避免滚动或重绘时重复解析大 JSON。
    pub fn prepared_json(&self, artifact_id: &str, raw_json: &str) -> Option<PreparedJson> {
        if let Some(cache) = self.cache.borrow().as_ref()
            && cache.artifact_id == artifact_id
        {
            return Some(PreparedJson {
                value: cache.value.clone(),
                tables: cache.tables.clone(),
                table_entries: cache.table_entries.clone(),
            });
        }
        let value = serde_json::from_str::<Value>(raw_json).ok()?;
        let value = Rc::new(value);
        let tables_map = detect_tabular_nodes(&value);
        let mut entries = Vec::new();
        collect_ordered_table_entries(&value, "$", "数据表", &tables_map, &mut entries);
        let tables = Rc::new(tables_map);
        let table_entries = Rc::new(entries);
        *self.cache.borrow_mut() = Some(JsonCache {
            artifact_id: artifact_id.to_string(),
            value: value.clone(),
            tables: tables.clone(),
            table_entries: table_entries.clone(),
        });
        Some(PreparedJson {
            value,
            tables,
            table_entries,
        })
    }

    pub fn apply(&mut self, action: JsonViewAction) {
        match action {
            JsonViewAction::SetMode(mode) => self.mode_override = Some(mode),
            JsonViewAction::SelectTable(path) => {
                self.selected_table_path = Some(path);
                self.mode_override = Some(JsonViewMode::Table);
                self.table_x_scroll = ScrollHandle::default();
                self.table_y_scroll = UniformListScrollHandle::new();
            }
            JsonViewAction::ToggleFormat => self.pretty = !self.pretty,
            JsonViewAction::ToggleNode { path, expanded } => {
                self.overrides.insert(path, expanded);
            }
            JsonViewAction::SetTableTree { path, tree } => {
                if tree {
                    self.table_tree.insert(path);
                } else {
                    self.table_tree.remove(&path);
                }
            }
            JsonViewAction::ExpandAll => {
                self.policy = ExpandPolicy::ExpandAll;
                self.overrides.clear();
            }
            JsonViewAction::CollapseAll => {
                self.policy = ExpandPolicy::CollapseAll;
                self.overrides.clear();
            }
        }
    }

    pub fn effective_mode(&self, table_entries: &[TableEntry]) -> JsonViewMode {
        let has_tables = !table_entries.is_empty();
        match self.mode_override {
            Some(JsonViewMode::Table) if !has_tables => JsonViewMode::Tree,
            Some(mode) => mode,
            None => {
                if has_tables {
                    JsonViewMode::Table
                } else {
                    JsonViewMode::Tree
                }
            }
        }
    }

    fn resolve_selected_table<'a>(&self, table_entries: &'a [TableEntry]) -> Option<&'a TableEntry> {
        if table_entries.is_empty() {
            return None;
        }
        if let Some(path) = self.selected_table_path.as_deref()
            && let Some(entry) = table_entries.iter().find(|(p, _, _)| p == path)
        {
            return Some(entry);
        }
        // 默认优先选择行数最多、其次列数最多的主表
        table_entries
            .iter()
            .max_by_key(|(_, _, t)| (t.row_count(), t.column_count()))
    }

    fn node_expanded(
        &self,
        path: &str,
        depth: usize,
        child_count: usize,
        is_array_item: bool,
        is_tabular: bool,
    ) -> bool {
        if let Some(expanded) = self.overrides.get(path) {
            return *expanded;
        }
        match self.policy {
            ExpandPolicy::ExpandAll => true,
            ExpandPolicy::CollapseAll => false,
            ExpandPolicy::Smart => {
                if depth == 0 || is_tabular {
                    true
                } else {
                    depth == 1 && !is_array_item && child_count <= 8
                }
            }
        }
    }

    fn inline_table_x_handle(&self, path: &str) -> ScrollHandle {
        self.inline_table_x_scrolls
            .borrow_mut()
            .entry(path.to_string())
            .or_default()
            .clone()
    }

    fn is_table_tree(&self, path: &str) -> bool {
        self.table_tree.contains(path)
    }
}

/// 按稳定遍历顺序收集已检测到的类表格子结构，供顶层「表格」视图选择与切换。
fn collect_ordered_table_entries(
    value: &Value,
    path: &str,
    label: &str,
    tables: &HashMap<String, Rc<DetectedTable>>,
    out: &mut Vec<TableEntry>,
) {
    if let Some(table) = tables.get(path) {
        out.push((path.to_string(), label.to_string(), table.clone()));
        return;
    }
    match value {
        Value::Array(items) => {
            for (idx, child) in items.iter().enumerate() {
                collect_ordered_table_entries(
                    child,
                    &format!("{path}/{idx}"),
                    &format!("[{idx}]"),
                    tables,
                    out,
                );
            }
        }
        Value::Object(map) => {
            for (idx, (key, child)) in map.iter().enumerate() {
                collect_ordered_table_entries(
                    child,
                    &format!("{path}/{idx}"),
                    key.as_str(),
                    tables,
                    out,
                );
            }
        }
        _ => {}
    }
}

/// 渲染撑满父容器高度、内部独立滚动的 JSON 查看器：
/// 检测到表格时默认进入「表格」主视图，并支持在「表格 / 树形 / 原始」间切换。
pub fn render_json_viewer(
    base_id: String,
    prepared: PreparedJson,
    raw_json: &str,
    state: &JsonViewState,
    on_action: JsonActionCb,
) -> AnyElement {
    let PreparedJson {
        value,
        tables,
        table_entries,
    } = prepared;
    let active_mode = state.effective_mode(&table_entries);
    let selected_table = state.resolve_selected_table(&table_entries);
    let toolbar = render_toolbar(
        &base_id,
        &value,
        active_mode,
        selected_table,
        !table_entries.is_empty(),
        state,
        on_action.clone(),
    );
    let panel_key = match (active_mode, selected_table) {
        (JsonViewMode::Table, Some((sel_path, _, _))) => {
            format!("{base_id}-panel-table-{sel_path}")
        }
        _ => format!("{base_id}-panel-{active_mode:?}"),
    };
    let content = match active_mode {
        JsonViewMode::Table => render_table_mode(
            &base_id,
            &value,
            &table_entries,
            selected_table,
            state,
            &on_action,
        ),
        JsonViewMode::Tree => render_tree(&base_id, &value, &tables, state, &on_action),
        JsonViewMode::Raw => render_raw(&base_id, &value, raw_json, state.pretty),
    };
    div()
        .flex_1()
        .w_full()
        .h_full()
        .min_w_0()
        .min_h_0()
        .rounded_lg()
        .bg(theme::bg_root())
        .border_1()
        .border_color(theme::border_subtle())
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(toolbar)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .child(theme::tab_switch_transition(panel_key, content)),
        )
        .into_any_element()
}

fn render_toolbar(
    base_id: &str,
    value: &Value,
    active_mode: JsonViewMode,
    selected_table: Option<&TableEntry>,
    has_tables: bool,
    state: &JsonViewState,
    on_action: JsonActionCb,
) -> AnyElement {
    let mut mode_group = div()
        .flex()
        .items_center()
        .gap_0p5()
        .p(px(2.0))
        .rounded_lg()
        .bg(theme::bg_sidebar())
        .border_1()
        .border_color(theme::border_subtle());

    if has_tables {
        mode_group = mode_group.child(json_mode_segment_button(
            format!("{base_id}-mode-table"),
            "表格",
            IconName::Table,
            active_mode == JsonViewMode::Table,
            JsonViewAction::SetMode(JsonViewMode::Table),
            on_action.clone(),
        ));
    }

    mode_group = mode_group
        .child(json_mode_segment_button(
            format!("{base_id}-mode-tree"),
            "树形",
            IconName::ListTree,
            active_mode == JsonViewMode::Tree,
            JsonViewAction::SetMode(JsonViewMode::Tree),
            on_action.clone(),
        ))
        .child(json_mode_segment_button(
            format!("{base_id}-mode-raw"),
            "原始",
            IconName::Code,
            active_mode == JsonViewMode::Raw,
            JsonViewAction::SetMode(JsonViewMode::Raw),
            on_action.clone(),
        ));

    let mut controls = div()
        .flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(mode_group);

    match active_mode {
        JsonViewMode::Table => {}
        JsonViewMode::Tree => {
            controls = controls.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(json_pill_button(
                        format!("{base_id}-expand-all"),
                        "展开",
                        Some(IconName::ListChevronsUpDown),
                        false,
                        JsonViewAction::ExpandAll,
                        on_action.clone(),
                    ))
                    .child(json_pill_button(
                        format!("{base_id}-collapse-all"),
                        "折叠",
                        Some(IconName::ListChevronsDownUp),
                        false,
                        JsonViewAction::CollapseAll,
                        on_action,
                    )),
            );
        }
        JsonViewMode::Raw => {
            controls = controls.child(json_pill_button(
                format!("{base_id}-format-toggle"),
                "格式化",
                Some(IconName::Braces),
                state.pretty,
                JsonViewAction::ToggleFormat,
                on_action,
            ));
        }
    }

    let summary_text = match (active_mode, selected_table) {
        (JsonViewMode::Table, Some((_, _, table))) => {
            format!("{} 行 × {} 列", table.row_count(), table.column_count())
        }
        _ => root_summary(value),
    };

    let top_inner_r = theme::concentric_inner_radius_px(theme::RADIUS_ROW_PX, 1.0);
    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .px_3()
        .py_2()
        .rounded_t(px(top_inner_r))
        .bg(theme::bg_elevated())
        .border_b_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .min_w_0()
                .child(theme::icon_sm(
                    if active_mode == JsonViewMode::Table {
                        IconName::Table
                    } else {
                        IconName::Braces
                    },
                    theme::accent_text(),
                ))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child("JSON"),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_xs()
                        .font_family(theme::mono_font())
                        .text_color(theme::text_muted())
                        .truncate()
                        .child(summary_text),
                ),
        )
        .child(controls)
        .into_any_element()
}

fn render_table_mode(
    base_id: &str,
    value: &Rc<Value>,
    table_entries: &[TableEntry],
    selected_table: Option<&TableEntry>,
    state: &JsonViewState,
    on_action: &JsonActionCb,
) -> AnyElement {
    let Some((sel_path, _sel_label, sel_table)) = selected_table else {
        return div()
            .flex_1()
            .size_full()
            .min_h_0()
            .p_6()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_1p5()
            .child(theme::icon_md(IconName::Table, theme::text_muted()))
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("未检测到可表格化的二维数组，请切换到「树形」或「原始」视图。"),
            )
            .into_any_element();
    };

    let mut wrapper = div()
        .flex_1()
        .w_full()
        .h_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .flex()
        .flex_col();

    // 收集顶层标量元数据字段（如 symbol、row_count），以紧凑单行展示在表格顶部
    let mut meta_items: Vec<String> = Vec::new();
    if let Value::Object(map) = value.as_ref() {
        for (k, v) in map.iter() {
            match v {
                Value::String(s) => {
                    let preview: String = s.chars().take(48).collect();
                    meta_items.push(format!("{k}: {preview}"));
                }
                Value::Number(n) => meta_items.push(format!("{k}: {n}")),
                Value::Bool(b) => meta_items.push(format!("{k}: {b}")),
                _ => {}
            }
            if meta_items.len() >= 6 {
                break;
            }
        }
    }

    if !meta_items.is_empty() || table_entries.len() > 1 {
        let mut strip = div()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .px_3()
            .py_1p5()
            .bg(theme::bg_surface())
            .border_b_1()
            .border_color(theme::border_subtle())
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2();

        if table_entries.len() > 1 {
            let mut tabs = div().flex().flex_wrap().items_center().gap_1p5();
            for (idx, (path, label, tbl)) in table_entries.iter().enumerate() {
                let is_active = path == sel_path;
                let cb = on_action.clone();
                let target_path = path.clone();
                tabs = tabs.child(
                    div()
                        .id(format!("{base_id}-table-tab-{idx}"))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px_2()
                        .py(px(2.0))
                        .rounded_md()
                        .cursor_pointer()
                        .border_1()
                        .border_color(if is_active {
                            theme::border_focus()
                        } else {
                            theme::border_subtle()
                        })
                        .bg(if is_active {
                            theme::accent_bg()
                        } else {
                            theme::button_surface()
                        })
                        .hover(move |s| {
                            s.bg(if is_active {
                                theme::accent_bg()
                            } else {
                                theme::button_surface_hover()
                            })
                        })
                        .active(|s| s.bg(theme::button_surface_active()))
                        .text_xs()
                        .font_family(theme::mono_font())
                        .font_weight(if is_active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if is_active {
                            theme::accent_text()
                        } else {
                            theme::text_secondary()
                        })
                        .on_click(move |_, _, cx| {
                            cb(JsonViewAction::SelectTable(target_path.clone()), cx);
                        })
                        .child(format!("{label} ({})", tbl.row_count())),
                );
            }
            strip = strip.child(tabs);
        }

        if !meta_items.is_empty() {
            strip = strip.child(
                div()
                    .min_w_0()
                    .font_family(theme::mono_font())
                    .text_xs()
                    .text_color(theme::text_muted())
                    .truncate()
                    .child(meta_items.join(" · ")),
            );
        }

        wrapper = wrapper.child(strip);
    }

    wrapper
        .child(render_full_height_table_body(
            &format!("{base_id}-main-{sel_path}"),
            value,
            sel_path,
            sel_table,
            &state.table_x_scroll,
            &state.table_y_scroll,
        ))
        .into_any_element()
}

fn json_mode_segment_button(
    id: String,
    label: &'static str,
    icon: IconName,
    active: bool,
    action: JsonViewAction,
    on_action: JsonActionCb,
) -> AnyElement {
    div()
        .id(id)
        .flex_shrink_0()
        .whitespace_nowrap()
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .py(px(2.5))
        .rounded_md()
        .cursor_pointer()
        .border_1()
        .border_color(if active {
            theme::border_focus()
        } else {
            theme::bg_sidebar()
        })
        .bg(if active {
            theme::accent_bg()
        } else {
            theme::bg_sidebar()
        })
        .hover(move |s| {
            s.bg(if active {
                theme::accent_bg()
            } else {
                theme::bg_hover()
            })
        })
        .active(|s| s.bg(theme::bg_active_tab()))
        .text_xs()
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(if active {
            theme::accent_text()
        } else {
            theme::text_secondary()
        })
        .on_click(move |_, _, cx| on_action(action.clone(), cx))
        .child(theme::icon_xs(
            icon,
            if active {
                theme::accent_text()
            } else {
                theme::text_muted()
            },
        ))
        .child(label)
        .into_any_element()
}

fn json_pill_button(
    id: String,
    label: &'static str,
    icon: Option<IconName>,
    active: bool,
    action: JsonViewAction,
    on_action: JsonActionCb,
) -> AnyElement {
    let mut button = div()
        .id(id)
        .flex_shrink_0()
        .whitespace_nowrap()
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .py(px(3.0))
        .rounded_md()
        .cursor_pointer()
        .border_1()
        .border_color(if active {
            theme::border_focus()
        } else {
            theme::border_subtle()
        })
        .bg(if active {
            theme::accent_bg()
        } else {
            theme::button_surface()
        })
        .hover(move |s| {
            s.bg(if active {
                theme::accent_bg()
            } else {
                theme::button_surface_hover()
            })
        })
        .active(|s| s.bg(theme::button_surface_active()))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(if active {
            theme::accent_text()
        } else {
            theme::text_secondary()
        })
        .on_click(move |_, _, cx| on_action(action.clone(), cx));

    if let Some(icon) = icon {
        button = button.child(theme::icon_xs(
            icon,
            if active {
                theme::accent_text()
            } else {
                theme::text_muted()
            },
        ));
    }
    button.child(label).into_any_element()
}

fn render_tree(
    base_id: &str,
    value: &Rc<Value>,
    tables: &HashMap<String, Rc<DetectedTable>>,
    state: &JsonViewState,
    on_action: &JsonActionCb,
) -> AnyElement {
    let mut ctx = TreeRenderCtx {
        base_id,
        root: value,
        tables,
        state,
        on_action,
        budget: TreeBudget::new(),
    };
    let mut root = div()
        .id(format!("{base_id}-tree-scroll"))
        .flex_1()
        .w_full()
        .min_w_0()
        .min_h_0()
        .overflow_y_scrollbar()
        .p_3()
        .pr(px(12.0 + theme::SCROLLBAR_GUTTER_PX))
        .flex()
        .flex_col();
    if let Some(node) = render_node(value.as_ref(), None, None, "$", 0, &mut ctx) {
        root = root.child(node);
    }
    if ctx.budget.truncated {
        root = root.child(
            div()
                .mt_2()
                .px_1()
                .text_xs()
                .text_color(theme::text_muted())
                .child(format!(
                    "已省略其余节点以保持渲染流畅（最多 {} 个节点），完整数据请切换到「原始」视图查看。",
                    TreeBudget::MAX_NODES
                )),
        );
    }
    root.into_any_element()
}

struct TreeRenderCtx<'a> {
    base_id: &'a str,
    root: &'a Rc<Value>,
    tables: &'a HashMap<String, Rc<DetectedTable>>,
    state: &'a JsonViewState,
    on_action: &'a JsonActionCb,
    budget: TreeBudget,
}

struct TreeBudget {
    remaining: usize,
    truncated: bool,
}

impl TreeBudget {
    const MAX_NODES: usize = 1500;

    fn new() -> Self {
        Self {
            remaining: Self::MAX_NODES,
            truncated: false,
        }
    }

    fn take(&mut self) -> bool {
        if self.remaining == 0 {
            self.truncated = true;
            false
        } else {
            self.remaining -= 1;
            true
        }
    }
}

fn render_node(
    value: &Value,
    key: Option<&str>,
    index: Option<usize>,
    path: &str,
    depth: usize,
    ctx: &mut TreeRenderCtx<'_>,
) -> Option<AnyElement> {
    if !ctx.budget.take() {
        return None;
    }

    let child_count = match value {
        Value::Object(map) => map.len(),
        Value::Array(items) => items.len(),
        _ => 0,
    };
    let table = ctx.tables.get(path).cloned();
    let is_tabular = table.is_some();
    let table_tree_mode = is_tabular && ctx.state.is_table_tree(path);
    let expandable = matches!(value, Value::Object(_) | Value::Array(_)) && child_count > 0;
    let expanded = expandable
        && ctx
            .state
            .node_expanded(path, depth, child_count, index.is_some(), is_tabular);

    let mut header = div()
        .id(format!("{}-node-{path}", ctx.base_id))
        .w_full()
        .min_w_0()
        .flex()
        .gap_1()
        .px_1()
        .py(px(1.5))
        .rounded_sm();
    if expandable {
        let cb = ctx.on_action.clone();
        let toggle_path = path.to_string();
        header = header
            .items_center()
            .cursor_pointer()
            .hover(|s| s.bg(theme::bg_hover()))
            .active(|s| s.bg(theme::bg_active_tab()))
            .on_click(move |_, _, cx| {
                cb(
                    JsonViewAction::ToggleNode {
                        path: toggle_path.clone(),
                        expanded: !expanded,
                    },
                    cx,
                );
            })
            .child(theme::icon_xs(
                if expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                },
                theme::text_muted(),
            ));
    } else {
        header = header
            .items_start()
            .child(div().w(px(12.0)).flex_shrink_0());
    }

    if let Some(idx) = index {
        header = header.child(
            div()
                .flex_shrink_0()
                .font_family(theme::mono_font())
                .text_xs()
                .text_color(theme::text_muted())
                .child(format!("{idx}")),
        );
    }
    if let Some(k) = key {
        header = header.child(
            div()
                .flex_shrink_0()
                .font_family(theme::mono_font())
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text_primary())
                .child(format!("{k}:")),
        );
    }

    match value {
        Value::Object(_) | Value::Array(_) => {
            let summary = container_summary(value, expanded);
            let summary = if is_tabular {
                if table_tree_mode {
                    format!("{summary} · JSON")
                } else {
                    format!("{summary} · 表格")
                }
            } else {
                summary
            };
            header = header.child(
                div()
                    .min_w_0()
                    .flex_1()
                    .font_family(theme::mono_font())
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child(summary),
            );
        }
        primitive => {
            let (text, color) = primitive_text(primitive);
            header = header.child(
                div()
                    .min_w_0()
                    .flex_1()
                    .font_family(theme::mono_font())
                    .text_xs()
                    .text_color(color)
                    .child(text),
            );
        }
    }

    let mut node = div().w_full().min_w_0().flex().flex_col().child(header);
    if expanded {
        let mut children = div()
            .flex()
            .flex_col()
            .ml(px(10.0))
            .pl(px(5.0))
            .border_l_1()
            .border_color(theme::border_subtle());
        if let Some(table) = table {
            let cb = ctx.on_action.clone();
            let toggle_path = path.to_string();
            let on_set_tree: TableModeCb = Rc::new(Box::new(move |tree, cx| {
                cb(
                    JsonViewAction::SetTableTree {
                        path: toggle_path.clone(),
                        tree,
                    },
                    cx,
                );
            }));
            let table_base_id = format!("{}-tbl-{}", ctx.base_id, path);
            children = children.child(render_table_toggle_bar(
                &table_base_id,
                &table,
                table_tree_mode,
                on_set_tree,
            ));
            if table_tree_mode {
                children = append_tree_children(children, value, path, depth, ctx);
            } else {
                let x_handle = ctx.state.inline_table_x_handle(path);
                children = children.child(render_inline_table_body(
                    &table_base_id,
                    ctx.root,
                    path,
                    &table,
                    &x_handle,
                ));
            }
        } else {
            children = append_tree_children(children, value, path, depth, ctx);
        }
        node = node.child(children);
    }

    Some(node.into_any_element())
}

fn append_tree_children(
    mut children: gpui_kit::Div,
    value: &Value,
    path: &str,
    depth: usize,
    ctx: &mut TreeRenderCtx<'_>,
) -> gpui_kit::Div {
    match value {
        Value::Object(map) => {
            for (idx, (child_key, child_value)) in map.iter().enumerate() {
                let child_path = format!("{path}/{idx}");
                let Some(child) = render_node(
                    child_value,
                    Some(child_key.as_str()),
                    None,
                    &child_path,
                    depth + 1,
                    ctx,
                ) else {
                    break;
                };
                children = children.child(child);
            }
        }
        Value::Array(items) => {
            for (idx, child_value) in items.iter().enumerate() {
                let child_path = format!("{path}/{idx}");
                let Some(child) =
                    render_node(child_value, None, Some(idx), &child_path, depth + 1, ctx)
                else {
                    break;
                };
                children = children.child(child);
            }
        }
        _ => {}
    }
    children
}

fn render_raw(base_id: &str, value: &Value, raw_json: &str, pretty: bool) -> AnyElement {
    let text = format_json_text(value, raw_json, pretty);
    div()
        .id(format!("{base_id}-raw-scroll"))
        .flex_1()
        .w_full()
        .min_w_0()
        .min_h_0()
        .overflow_y_scrollbar()
        .p_3()
        .pr(px(12.0 + theme::SCROLLBAR_GUTTER_PX))
        .child(
            div()
                .w_full()
                .min_w_0()
                .font_family(theme::mono_font())
                .text_xs()
                .text_color(theme::text_secondary())
                .child(text),
        )
        .into_any_element()
}

fn format_json_text(value: &Value, raw_json: &str, pretty: bool) -> String {
    if pretty {
        serde_json::to_string_pretty(value).unwrap_or_else(|_| raw_json.to_string())
    } else {
        raw_json.to_string()
    }
}

fn root_summary(value: &Value) -> String {
    match value {
        Value::Object(map) => format!("对象 · {} 个字段", map.len()),
        Value::Array(items) => format!("数组 · {} 项", items.len()),
        Value::String(_) => "字符串".to_string(),
        Value::Number(_) => "数字".to_string(),
        Value::Bool(_) => "布尔".to_string(),
        Value::Null => "null".to_string(),
    }
}

fn container_summary(value: &Value, expanded: bool) -> String {
    match value {
        Value::Object(map) => {
            if !expanded && !map.is_empty() {
                let preview = map
                    .keys()
                    .take(3)
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join(", ");
                if map.len() > 3 {
                    format!("{{ {preview}, … }}")
                } else {
                    format!("{{ {preview} }}")
                }
            } else {
                format!("{{ {} 个字段 }}", map.len())
            }
        }
        Value::Array(items) => format!("[ {} 项 ]", items.len()),
        _ => String::new(),
    }
}

fn primitive_text(value: &Value) -> (String, Hsla) {
    match value {
        Value::String(s) => (
            serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\"")),
            theme::ma_sma5(),
        ),
        Value::Number(n) => (n.to_string(), theme::ma_sma20()),
        Value::Bool(b) => (b.to_string(), theme::ma_sma10()),
        Value::Null => ("null".to_string(), theme::text_muted()),
        other => (other.to_string(), theme::text_secondary()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_table_when_tabular_and_tree_otherwise() {
        let mut state = JsonViewState::default();
        assert!(state.pretty);
        let non_tabular = state.prepared_json("art-plain", r#"{"a":1,"b":"x"}"#).unwrap();
        assert_eq!(state.effective_mode(&non_tabular.table_entries), JsonViewMode::Tree);

        let tabular = state
            .prepared_json(
                "art-candles",
                r#"{"symbol":"600036.SS","candles":[{"date":"2026-12-24","close":43.68},{"date":"2026-12-25","close":43.80}]}"#,
            )
            .unwrap();
        assert_eq!(tabular.table_entries.len(), 1);
        assert_eq!(tabular.table_entries[0].1, "candles");
        assert_eq!(state.effective_mode(&tabular.table_entries), JsonViewMode::Table);

        state.apply(JsonViewAction::SetMode(JsonViewMode::Raw));
        assert_eq!(state.effective_mode(&tabular.table_entries), JsonViewMode::Raw);
        state.apply(JsonViewAction::SelectTable("$/1".to_string()));
        assert_eq!(state.effective_mode(&tabular.table_entries), JsonViewMode::Table);
        assert_eq!(
            state.resolve_selected_table(&tabular.table_entries).unwrap().0,
            "$/1"
        );

        assert!(state.node_expanded("$", 0, 4, false, false));
        assert!(state.node_expanded("$/2", 1, 6, false, false));
        assert!(!state.node_expanded("$/3", 1, 96, false, false));
        assert!(state.node_expanded("$/3", 1, 96, false, true));
        assert!(!state.node_expanded("$/3/0", 2, 8, false, false));
        assert!(!state.node_expanded("$/0", 1, 8, true, false));
    }

    #[test]
    fn caches_prepared_json_and_detected_tables() {
        let state = JsonViewState::default();
        let raw = r#"{"symbol":"X","candles":[{"a":1},{"a":2}]}"#;
        let first = state.prepared_json("art-1", raw).expect("valid json");
        assert!(first.tables.contains_key("$/1"));
        let second = state.prepared_json("art-1", raw).expect("cached json");
        assert!(Rc::ptr_eq(&first.value, &second.value));
        assert!(Rc::ptr_eq(
            first.tables.get("$/1").unwrap(),
            second.tables.get("$/1").unwrap()
        ));
    }

    #[test]
    fn node_overrides_policies_and_table_tree_toggle_work() {
        let mut state = JsonViewState::default();
        state.apply(JsonViewAction::ToggleNode {
            path: "$/3".to_string(),
            expanded: true,
        });
        assert!(state.node_expanded("$/3", 1, 96, false, false));

        state.apply(JsonViewAction::SetTableTree {
            path: "$/3".to_string(),
            tree: true,
        });
        assert!(state.is_table_tree("$/3"));
        state.apply(JsonViewAction::SetTableTree {
            path: "$/3".to_string(),
            tree: false,
        });
        assert!(!state.is_table_tree("$/3"));

        state.apply(JsonViewAction::CollapseAll);
        assert!(!state.node_expanded("$", 0, 4, false, false));
        state.apply(JsonViewAction::ToggleNode {
            path: "$".to_string(),
            expanded: true,
        });
        assert!(state.node_expanded("$", 0, 4, false, false));

        state.apply(JsonViewAction::ExpandAll);
        assert!(state.node_expanded("$/3/0", 2, 8, false, false));
        state.apply(JsonViewAction::ToggleNode {
            path: "$/3/0".to_string(),
            expanded: false,
        });
        assert!(!state.node_expanded("$/3/0", 2, 8, false, false));
        assert!(state.node_expanded("$/3/1", 2, 8, false, false));
    }

    #[test]
    fn format_toggle_switches_between_compact_and_pretty() {
        let raw = r#"{"a":[1,2],"b":"x"}"#;
        let value: Value = serde_json::from_str(raw).unwrap();
        let compact = format_json_text(&value, raw, false);
        assert_eq!(compact, raw);
        let pretty = format_json_text(&value, raw, true);
        assert!(pretty.contains('\n'));
        assert!(pretty.contains("  \"a\""));
    }

    #[test]
    fn container_summary_previews_collapsed_object_fields() {
        let value: Value = serde_json::from_str(r#"{"a":1,"b":2,"c":3,"d":4}"#).unwrap();
        assert_eq!(container_summary(&value, false), "{ a, b, c, … }");
        assert_eq!(container_summary(&value, true), "{ 4 个字段 }");
    }
}
