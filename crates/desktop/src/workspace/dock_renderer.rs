use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, Axis, Context, Div, Entity, FontWeight,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, Render,
    ScrollHandle, SharedString, Stateful, StatefulInteractiveElement, StyleRefinement, Styled,
    WeakEntity, Window,
    assets::IconName,
    base::{Placement, ResizeHandleContext, ResizeHandleState},
    component::dock::{
        DockArea, DockAreaRenderer, DockPlacement, DragPanel, DropIndicator, InsertTarget, NodeId,
        PaneRef, TabGroupContext, TabGroupRenderer,
    },
    component::tooltip::Tooltip,
    div,
    prelude::FluentBuilder as _,
    px, size,
};

use crate::theme;

use super::panels::{TabHeaderMeta, WorkspaceTabPanel};

pub struct FolioDragPreview {
    icon: IconName,
    title: SharedString,
}

impl Render for FolioDragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("folio-tab-drag-preview")
            .h(px(32.0))
            .px_3()
            .rounded_lg()
            .bg(theme::bg_elevated())
            .border_1()
            .border_color(theme::border_focus())
            .shadow_md()
            .flex()
            .items_center()
            .gap_1p5()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::text_primary())
            .child(theme::icon_xs(self.icon, theme::accent_text()))
            .child(self.title.clone())
    }
}

pub struct FolioDockRenderer {
    dock_area: WeakEntity<DockArea>,
}

impl FolioDockRenderer {
    pub fn new(dock_area: WeakEntity<DockArea>) -> Self {
        Self { dock_area }
    }
}

impl DockAreaRenderer for FolioDockRenderer {
    fn frame(&self, _window: &mut Window, _cx: &mut App) -> Stateful<Div> {
        div().id("folio-center-dock-frame").bg(theme::bg_root())
    }

    fn center_frame(&self, _window: &mut Window, _cx: &mut App) -> Stateful<Div> {
        div().id("folio-center-dock-column").bg(theme::bg_root())
    }

    fn split_frame(
        &self,
        node: NodeId,
        _axis: Axis,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Stateful<Div> {
        div()
            .id(("folio-dock-split", node.as_u64()))
            .bg(theme::bg_root())
    }

    fn render_split_handle(
        &self,
        handle: &ResizeHandleContext,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<AnyElement> {
        let highlighted = handle.is_active() || handle.state() != ResizeHandleState::Idle;
        let color = if highlighted {
            theme::border_focus()
        } else {
            theme::border_subtle()
        };
        let thickness = if highlighted { px(2.0) } else { px(1.0) };
        let line = match handle.axis() {
            Axis::Horizontal => div().w(thickness).h_full().bg(color),
            Axis::Vertical => div().h(thickness).w_full().bg(color),
        };
        Some(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(line)
                .into_any_element(),
        )
    }

    fn tab_group_renderer(&self) -> Rc<dyn TabGroupRenderer> {
        Rc::new(FolioTabGroupRenderer::new(self.dock_area.clone()))
    }
}

struct FolioTabGroupRenderer {
    dock_area: WeakEntity<DockArea>,
    scroll_handle: ScrollHandle,
    last_active_ix: Rc<Cell<Option<usize>>>,
}

impl FolioTabGroupRenderer {
    fn new(dock_area: WeakEntity<DockArea>) -> Self {
        Self {
            dock_area,
            scroll_handle: ScrollHandle::default(),
            last_active_ix: Rc::new(Cell::new(None)),
        }
    }

    fn center_has_splits(&self, cx: &App) -> bool {
        self.dock_area
            .upgrade()
            .and_then(|area| {
                area.read(cx)
                    .layout(DockPlacement::Center)
                    .map(|tree| matches!(tree.root().kind(), PaneRef::Split { .. }))
            })
            .unwrap_or(false)
    }
}

impl TabGroupRenderer for FolioTabGroupRenderer {
    fn frame(&self, group: &TabGroupContext, _window: &mut Window, _cx: &mut App) -> Stateful<Div> {
        div()
            .id(("folio-tab-group", group.node().as_u64()))
            .bg(theme::bg_root())
    }

    fn content_frame(
        &self,
        group: &TabGroupContext,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Stateful<Div> {
        div()
            .id(("folio-tab-group-content", group.node().as_u64()))
            .relative()
            .bg(theme::bg_root())
    }

    fn render_active_panel(
        &self,
        panel: AnyView,
        group: &TabGroupContext,
        _window: &mut Window,
        _cx: &mut App,
    ) -> AnyElement {
        if group.is_collapsed() {
            return div().into_any_element();
        }
        div()
            .id(("folio-tab-content", group.node().as_u64()))
            .relative()
            .flex_1()
            .size_full()
            .overflow_hidden()
            .child(panel.cached(StyleRefinement::default().absolute().size_full()))
            .into_any_element()
    }

    fn render_tab_bar(
        &self,
        group: &TabGroupContext,
        _window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let node = group.node();
        let tabs_count = group.panels().len();
        let active_ix = group.active_ix();
        let displayed = group.active_panel().map(|p| p.panel_id(cx));
        let visible: Vec<usize> = group
            .panels()
            .iter()
            .enumerate()
            .filter(|(_, p)| p.visible(cx))
            .map(|(ix, _)| ix)
            .collect();
        let displayed_ix =
            displayed.and_then(|id| group.panels().iter().position(|p| p.panel_id(cx) == id));

        if self.last_active_ix.replace(Some(active_ix)) != Some(active_ix)
            && let Some(visible_ix) = visible.iter().position(|ix| *ix == active_ix)
        {
            self.scroll_handle.scroll_to_item(visible_ix);
        }

        let draggable = group.is_draggable();
        let droppable = group.is_droppable();
        let zoomed = group.is_zoomed();
        let has_splits = self.center_has_splits(cx);

        let mut tab_strip = div()
            .id(("folio-tab-strip", node.as_u64()))
            .track_scroll(&self.scroll_handle)
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_x_scroll()
            .flex()
            .items_center()
            .gap_1p5();

        for ix in visible {
            let panel = &group.panels()[ix];
            let panel_id = panel.panel_id(cx);
            let active = Some(ix) == displayed_ix;
            let meta = panel
                .as_any()
                .downcast_ref::<Entity<WorkspaceTabPanel>>()
                .map(|entity| entity.read(cx).tab_meta(cx))
                .unwrap_or_else(|| TabHeaderMeta::Settings {
                    title: panel.panel_name(cx).to_string(),
                });
            let (drag_icon, drag_title, tooltip_text) = match &meta {
                TabHeaderMeta::Stock {
                    symbol,
                    short_name,
                    tooltip_text,
                    ..
                } => {
                    let t = match short_name {
                        Some(name) if !name.is_empty() && name != symbol => {
                            format!("{symbol} {name}")
                        }
                        _ => symbol.clone(),
                    };
                    (
                        IconName::ChartCandlestick,
                        SharedString::from(t),
                        tooltip_text.clone(),
                    )
                }
                TabHeaderMeta::Report {
                    icon,
                    title,
                    full_title,
                    ..
                } => (*icon, SharedString::from(title.clone()), full_title.clone()),
                TabHeaderMeta::Settings { title } => (
                    IconName::Settings,
                    SharedString::from(title.clone()),
                    title.clone(),
                ),
            };
            let can_close = group.is_panel_closable(panel_id, cx);
            let drag = draggable.then(|| group.drag_panel(ix, cx)).flatten();

            let mut tab_el = div()
                .id(("folio-tab", (node.as_u64() << 16) ^ (ix as u64)))
                .relative()
                .flex_shrink_0()
                .whitespace_nowrap()
                .h(px(32.0))
                .px_2p5()
                .rounded_lg()
                .border_1()
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_1p5()
                .text_xs()
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .bg(if active {
                    theme::bg_elevated()
                } else {
                    theme::bg_sidebar()
                })
                .border_color(if active {
                    theme::border_focus()
                } else {
                    theme::bg_sidebar()
                })
                .hover(move |s| {
                    if active {
                        s.bg(theme::bg_elevated())
                            .border_color(theme::border_focus())
                    } else {
                        s.bg(theme::bg_hover())
                            .border_color(theme::border_subtle())
                    }
                })
                .active(|s| s.bg(theme::bg_active_tab()))
                .text_color(if active {
                    theme::text_primary()
                } else {
                    theme::text_secondary()
                })
                .tooltip(move |window, cx| Tooltip::new(tooltip_text.clone()).build(window, cx))
                .on_click({
                    let group = group.clone();
                    let last_active_ix = self.last_active_ix.clone();
                    move |_, window, cx| {
                        last_active_ix.set(Some(ix));
                        group.select_tab(ix, window, cx);
                    }
                })
                .when(can_close, |el| {
                    let group = group.clone();
                    el.on_mouse_down(
                        MouseButton::Middle,
                        move |_: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            group.close(panel_id, window, cx);
                        },
                    )
                })
                .when_some(drag, |el, drag| {
                    let drag_title = drag_title.clone();
                    el.on_drag(drag, move |drag, offset, _, cx| {
                        cx.stop_propagation();
                        drag.set_drag_offset(offset);
                        drag.set_preview_size(size(px(164.0), px(32.0)));
                        cx.new(|_| FolioDragPreview {
                            icon: drag_icon,
                            title: drag_title.clone(),
                        })
                    })
                })
                .when(droppable, |el| {
                    let group_drop = group.clone();
                    el.child(
                        div()
                            .id((
                                "folio-tab-drop-overlay",
                                (node.as_u64() << 16) ^ (ix as u64),
                            ))
                            .absolute()
                            .inset_0()
                            .rounded_lg()
                            .drag_over::<DragPanel>(|s, _, _, _| {
                                s.border_1()
                                    .border_color(theme::border_focus())
                                    .bg(theme::accent_bg())
                            })
                            .on_drop(move |drag: &DragPanel, window, cx| {
                                group_drop.drop_panel(drag.clone(), Some(ix), true, window, cx);
                            }),
                    )
                });

            match meta {
                TabHeaderMeta::Stock {
                    symbol,
                    short_name,
                    region_short,
                    change_pct_text,
                    change_color,
                    ..
                } => {
                    tab_el = tab_el
                        .child(
                            div()
                                .px_1()
                                .py(px(1.0))
                                .rounded_sm()
                                .bg(if active {
                                    theme::accent_bg()
                                } else {
                                    theme::bg_surface()
                                })
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if active {
                                    theme::accent_text()
                                } else {
                                    theme::text_muted()
                                })
                                .child(region_short),
                        )
                        .child(
                            div()
                                .font_family(theme::mono_font())
                                .font_weight(if active {
                                    FontWeight::BOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if active {
                                    theme::text_primary()
                                } else {
                                    theme::text_secondary()
                                })
                                .child(symbol),
                        )
                        .when_some(short_name, |el, name| {
                            el.child(
                                div()
                                    .max_w(px(72.0))
                                    .truncate()
                                    .text_color(if active {
                                        theme::text_secondary()
                                    } else {
                                        theme::text_muted()
                                    })
                                    .child(name),
                            )
                        })
                        .when_some(change_pct_text, |el, pct| {
                            el.child(
                                div()
                                    .font_family(theme::mono_font())
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(change_color)
                                    .child(pct),
                            )
                        });
                }
                TabHeaderMeta::Report {
                    icon,
                    kind_label,
                    title,
                    ..
                } => {
                    tab_el = tab_el
                        .child(theme::icon_xs(
                            icon,
                            if active {
                                theme::accent_text()
                            } else {
                                theme::text_muted()
                            },
                        ))
                        .child(
                            div()
                                .px_1()
                                .py(px(1.0))
                                .rounded_sm()
                                .bg(theme::bg_surface())
                                .text_xs()
                                .text_color(if active {
                                    theme::accent_text()
                                } else {
                                    theme::text_muted()
                                })
                                .child(kind_label),
                        )
                        .child(div().max_w(px(180.0)).truncate().child(title));
                }
                TabHeaderMeta::Settings { title } => {
                    tab_el = tab_el
                        .child(theme::icon_xs(
                            IconName::Settings,
                            if active {
                                theme::accent_text()
                            } else {
                                theme::text_muted()
                            },
                        ))
                        .child(title);
                }
            }

            if can_close {
                let group_close = group.clone();
                tab_el = tab_el.child(
                    div()
                        .id(("folio-tab-close", (node.as_u64() << 16) ^ (ix as u64)))
                        .ml_0p5()
                        .size(px(16.0))
                        .rounded_sm()
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(theme::bg_active_tab()))
                        .active(|s| s.bg(theme::bg_hover()))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            group_close.close(panel_id, window, cx);
                        })
                        .child(theme::icon_xs(IconName::X, theme::text_muted())),
                );
            }

            tab_strip = tab_strip.child(tab_el);
        }

        // 尾部空白区域，支持拖拽到末尾排序或跨分屏合并
        tab_strip = tab_strip.child(
            div()
                .id(("folio-tab-empty-space", node.as_u64()))
                .flex_1()
                .min_w(px(28.0))
                .h_full()
                .when(droppable, |el| {
                    let group_drop = group.clone();
                    el.drag_over::<DragPanel>(|s, _, _, _| s.bg(theme::accent_bg()))
                        .on_drop(move |drag: &DragPanel, window, cx| {
                            let ix = (drag.source() == node).then(|| tabs_count.saturating_sub(1));
                            group_drop.drop_panel(drag.clone(), ix, true, window, cx);
                        })
                }),
        );

        let show_split_btn = tabs_count > 1 && !zoomed;
        let show_zoom_btn = zoomed || has_splits;

        let mut actions_box = div().flex_shrink_0();
        if show_split_btn || show_zoom_btn {
            actions_box = actions_box
                .h_full()
                .px_1p5()
                .flex()
                .items_center()
                .gap_1();

            if show_split_btn && let Some(active_panel) = group.active_panel() {
                let active_id = active_panel.panel_id(cx);
                let dock_area = self.dock_area.clone();
                actions_box = actions_box.child(
                    div()
                        .id(("folio-tab-split-right", node.as_u64()))
                        .size(px(24.0))
                        .rounded_sm()
                        .cursor_pointer()
                        .bg(theme::bg_sidebar())
                        .hover(|s| s.bg(theme::bg_hover()))
                        .active(|s| s.bg(theme::bg_active_tab()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .tooltip(|window, cx| {
                            Tooltip::new("将当前标签向右分屏对比").build(window, cx)
                        })
                        .on_click(move |_, window, cx| {
                            let _ = dock_area.update(cx, |area, cx| {
                                area.move_panel(
                                    active_id,
                                    InsertTarget::Split {
                                        node,
                                        placement: Placement::Right,
                                        size: None,
                                    },
                                    window,
                                    cx,
                                );
                            });
                        })
                        .child(theme::icon_xs(IconName::Columns2, theme::text_secondary())),
                );
            }

            if show_zoom_btn {
                let group_zoom = group.clone();
                let zoom_icon = if zoomed {
                    IconName::Minimize2
                } else {
                    IconName::Maximize2
                };
                let zoom_tip = if zoomed {
                    "还原分屏布局"
                } else {
                    "最大化当前面板"
                };
                actions_box = actions_box.child(
                    div()
                        .id(("folio-tab-zoom", node.as_u64()))
                        .size(px(24.0))
                        .rounded_sm()
                        .cursor_pointer()
                        .bg(if zoomed {
                            theme::accent_bg()
                        } else {
                            theme::bg_sidebar()
                        })
                        .hover(|s| s.bg(theme::bg_hover()))
                        .active(|s| s.bg(theme::bg_active_tab()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .tooltip(move |window, cx| Tooltip::new(zoom_tip).build(window, cx))
                        .on_click(move |_, window, cx| {
                            group_zoom.toggle_zoom(window, cx);
                        })
                        .child(theme::icon_xs(
                            zoom_icon,
                            if zoomed {
                                theme::accent_text()
                            } else {
                                theme::text_secondary()
                            },
                        )),
                );
            }
        }

        div()
            .id(("folio-tab-bar", node.as_u64()))
            .h(px(42.0))
            .w_full()
            .px_2()
            .py_1()
            .overflow_hidden()
            .bg(theme::bg_sidebar())
            .border_b_1()
            .border_color(theme::border_subtle())
            .flex()
            .items_center()
            .gap_1p5()
            .child(tab_strip)
            .child(actions_box)
            .into_any_element()
    }

    fn render_drop_indicator(
        &self,
        indicator: DropIndicator,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<AnyElement> {
        let to = indicator.to();
        let hint = match indicator.placement() {
            Some(Placement::Left) => "向左分屏",
            Some(Placement::Right) => "向右分屏",
            Some(Placement::Top) => "向上分屏",
            Some(Placement::Bottom) => "向下分屏",
            None => "合并到此标签组",
        };

        Some(
            div()
                .absolute()
                .left(to.origin().x)
                .top(to.origin().y)
                .w(to.size().width)
                .h(to.size().height)
                .bg(theme::accent_bg())
                .border_2()
                .border_color(theme::border_focus())
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .px_2p5()
                        .py_1()
                        .rounded_md()
                        .bg(theme::bg_elevated())
                        .border_1()
                        .border_color(theme::border_focus())
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child(hint),
                )
                .into_any_element(),
        )
    }
}
