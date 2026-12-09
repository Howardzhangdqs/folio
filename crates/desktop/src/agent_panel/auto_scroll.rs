#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowMode {
    Following,
    Detached,
}

pub const MIN_OVERFLOW_PX: f32 = 1.0;
pub const MOVE_EPSILON_PX: f32 = 0.5;
pub const AT_BOTTOM_THRESHOLD_PX: f32 = 16.0;
pub const JUMP_BUTTON_THRESHOLD_PX: f32 = 40.0;

#[derive(Debug, Clone)]
pub struct ChatAutoScroll {
    mode: FollowMode,
    pin_pending: bool,
    last_offset_y: f32,
    last_max_offset_y: f32,
    has_observed: bool,
}

impl Default for ChatAutoScroll {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatAutoScroll {
    pub fn new() -> Self {
        Self {
            mode: FollowMode::Following,
            pin_pending: false,
            last_offset_y: 0.0,
            last_max_offset_y: 0.0,
            has_observed: false,
        }
    }

    #[cfg(test)]
    pub fn mode(&self) -> FollowMode {
        self.mode
    }

    pub fn is_following(&self) -> bool {
        self.mode == FollowMode::Following
    }

    #[cfg(test)]
    pub fn is_detached(&self) -> bool {
        self.mode == FollowMode::Detached
    }

    pub fn force_follow(&mut self) {
        self.mode = FollowMode::Following;
        self.pin_pending = true;
    }

    /// 处理滚轮意图；返回值表示状态是否发生变化。
    /// GPUI 约定：delta_y > 0 表示向上滚（查看历史），delta_y < 0 表示向下滚（接近底部）。
    pub fn on_wheel(&mut self, delta_y: f32, offset_y: f32, max_offset_y: f32) -> bool {
        let max_y = max_offset_y.max(0.0);
        let dist = (max_y + offset_y).max(0.0);

        if delta_y > MOVE_EPSILON_PX && max_y > MIN_OVERFLOW_PX {
            if self.mode == FollowMode::Following {
                self.mode = FollowMode::Detached;
                self.pin_pending = false;
                return true;
            }
            return false;
        }

        if delta_y < -MOVE_EPSILON_PX
            && self.mode == FollowMode::Detached
            && (dist + delta_y) <= AT_BOTTOM_THRESHOLD_PX
        {
            self.mode = FollowMode::Following;
            self.pin_pending = false;
            return true;
        }

        false
    }

    /// 根据本帧观测到的 scroll offset 与 max_offset 同步状态（覆盖滚动条拖拽、内容收缩与回底判定）。
    pub fn sync(&mut self, offset_y: f32, max_offset_y: f32) {
        let max_y = max_offset_y.max(0.0);
        let dist = (max_y + offset_y).max(0.0);

        if !self.has_observed {
            self.last_offset_y = offset_y;
            self.last_max_offset_y = max_y;
            self.has_observed = true;
            if dist <= AT_BOTTOM_THRESHOLD_PX || max_y <= MIN_OVERFLOW_PX {
                self.pin_pending = false;
            }
            return;
        }

        let moved_up = offset_y > self.last_offset_y + MOVE_EPSILON_PX;
        let moved_down = offset_y < self.last_offset_y - MOVE_EPSILON_PX;
        let shrunk = max_y < self.last_max_offset_y - MOVE_EPSILON_PX;

        match self.mode {
            FollowMode::Following => {
                if self.pin_pending {
                    if dist <= AT_BOTTOM_THRESHOLD_PX || max_y <= MIN_OVERFLOW_PX {
                        self.pin_pending = false;
                    } else if moved_up && dist > AT_BOTTOM_THRESHOLD_PX && !shrunk {
                        self.mode = FollowMode::Detached;
                        self.pin_pending = false;
                    }
                } else if moved_up && dist > 2.0 && !shrunk {
                    self.mode = FollowMode::Detached;
                }
            }
            FollowMode::Detached => {
                if max_y <= MIN_OVERFLOW_PX
                    || ((moved_down || shrunk) && dist <= AT_BOTTOM_THRESHOLD_PX)
                {
                    self.mode = FollowMode::Following;
                    self.pin_pending = false;
                }
            }
        }

        self.last_offset_y = offset_y;
        self.last_max_offset_y = max_y;
    }

    pub fn should_show_jump_to_bottom(&self, offset_y: f32, max_offset_y: f32) -> bool {
        let max_y = max_offset_y.max(0.0);
        let dist = (max_y + offset_y).max(0.0);
        self.mode == FollowMode::Detached
            && max_y > MIN_OVERFLOW_PX
            && dist > JUMP_BUTTON_THRESHOLD_PX
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_following_stays_pinned_while_streaming_grows() {
        let mut s = ChatAutoScroll::new();
        assert_eq!(s.mode(), FollowMode::Following);
        s.sync(0.0, 0.0);
        assert!(s.is_following());

        s.sync(-120.0, 120.0);
        assert!(s.is_following());

        s.sync(-420.0, 420.0);
        assert!(s.is_following());
        assert!(!s.should_show_jump_to_bottom(-420.0, 420.0));
    }

    #[test]
    fn wheel_up_detaches_only_when_overflowing() {
        let mut s = ChatAutoScroll::new();
        // 未溢出时向上滚不脱离
        assert!(!s.on_wheel(24.0, 0.0, 0.0));
        assert!(s.is_following());

        // 溢出时向上滚立即脱离
        assert!(s.on_wheel(24.0, -300.0, 300.0));
        assert!(s.is_detached());

        // 再次向上滚不重复报告变化
        assert!(!s.on_wheel(24.0, -276.0, 300.0));
        assert!(s.is_detached());
    }

    #[test]
    fn detached_resumes_only_when_reaching_bottom_or_no_overflow() {
        let mut s = ChatAutoScroll::new();
        s.sync(-400.0, 400.0);
        assert!(s.on_wheel(40.0, -400.0, 400.0));
        assert!(s.is_detached());

        // 稍微上移仍保持 detached，且新内容增长也不拉回
        s.sync(-340.0, 400.0);
        s.sync(-340.0, 620.0);
        assert!(s.is_detached());

        // 向下滚动还没进阈值内不恢复
        assert!(!s.on_wheel(-100.0, -340.0, 620.0));
        assert!(s.is_detached());

        // 向下滚动落入底部阈值内立即恢复
        assert!(s.on_wheel(-280.0, -350.0, 620.0));
        assert!(s.is_following());

        // 再次脱离后，如果内容收缩到不溢出也恢复
        assert!(s.on_wheel(30.0, -300.0, 300.0));
        assert!(s.is_detached());
        s.sync(0.0, 0.0);
        assert!(s.is_following());
    }

    #[test]
    fn dragging_scrollbar_up_without_wheel_detaches() {
        let mut s = ChatAutoScroll::new();
        s.sync(-500.0, 500.0);
        assert!(s.is_following());

        // 没有 wheel 事件，但拖动滚动条使 offset_y 从 -500 变为 -420（且 max_offset 未缩小）
        s.sync(-420.0, 500.0);
        assert!(s.is_detached());
    }

    #[test]
    fn collapsing_content_clamp_does_not_falsely_detach() {
        let mut s = ChatAutoScroll::new();
        s.sync(-500.0, 500.0);
        assert!(s.is_following());

        // 思考段折叠导致 max_offset 从 500 缩小到 320，offset_y 被 clamp 到 -320
        s.sync(-320.0, 320.0);
        assert!(s.is_following());
    }

    #[test]
    fn force_follow_waits_for_prepaint_without_false_detach() {
        let mut s = ChatAutoScroll::new();
        s.sync(-400.0, 400.0);
        assert!(s.on_wheel(120.0, -400.0, 400.0));
        assert!(s.is_detached());
        s.sync(-250.0, 400.0);

        // 用户点击“回到底部”或发送新问题，当前帧尚未 prepaint（offset 仍为 -250），甚至消息追加使 max 涨到 480
        s.force_follow();
        assert!(s.is_following());
        s.sync(-250.0, 480.0);
        assert!(s.is_following());

        // 下一帧 prepaint 已落地到底部，pin_pending 清除并保持跟随
        s.sync(-480.0, 480.0);
        assert!(s.is_following());

        // 之后若再次向上拖动，可正常脱离
        s.sync(-380.0, 480.0);
        assert!(s.is_detached());
    }

    #[test]
    fn jump_button_visibility_respects_mode_and_threshold() {
        let mut s = ChatAutoScroll::new();
        s.sync(-300.0, 300.0);
        assert!(!s.should_show_jump_to_bottom(-300.0, 300.0));

        // 脱离但距离底部不超过 40px 时不展示
        s.on_wheel(20.0, -300.0, 300.0);
        assert!(s.is_detached());
        assert!(!s.should_show_jump_to_bottom(-270.0, 300.0));

        // 距离底部超过 40px 时展示
        s.sync(-250.0, 300.0);
        assert!(s.should_show_jump_to_bottom(-250.0, 300.0));

        // 回到阈值并 sync 恢复 Following 后不展示
        s.sync(-295.0, 300.0);
        assert!(s.is_following());
        assert!(!s.should_show_jump_to_bottom(-250.0, 300.0));
    }
}
