use std::sync::Arc;
use std::sync::atomic::Ordering;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use crate::events::{AgentEvent, PlanStep, PlanStepStatus, ResearchPlan};
use crate::models::ToolOutput;
use crate::skills::infer_primary_skill_id;
use crate::tools::ToolRuntimeEnv;

/// 预设任务步骤状态（避免模型传入自由拼写字符串）。
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TodoStatusInput {
    Pending,
    InProgress,
    Done,
    Skipped,
    Failed,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TodoItemInput {
    /// 可选步骤 ID（如 `"step-1"`）；留空将按顺序自动分配
    #[serde(default)]
    pub id: Option<String>,
    /// 简洁明确的祈使句步骤标题
    pub title: String,
    /// 步骤状态：`pending` | `in_progress` | `done` | `skipped` | `failed`
    pub status: String,
    /// 可选补充说明或跳过/失败原因
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateTodoListInput {
    /// 可选研究目标更新
    #[serde(default)]
    pub goal: Option<String>,
    /// 完整且有序的任务步骤列表（1..=12 项）
    pub steps: Vec<TodoItemInput>,
}

pub fn build_preset_plan(
    active_skill: Option<&str>,
    prompt: &str,
    active_symbol: Option<&str>,
) -> ResearchPlan {
    let task_key = active_skill
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| infer_primary_skill_id(prompt));

    let sym_detail = active_symbol.map(|s| format!("标的：{s}"));

    let (label, raw_titles): (&str, &[&str]) = match task_key {
        "dcf-valuation" => (
            "DCF 估值",
            &[
                "收集实时报价与自由现金流底座数据",
                "测算历史增速与资本结构假设",
                "执行两阶段 DCF 估值与 WACC 敏感性分析",
                "核验小数口径、安全边际并整理估值报告",
            ],
        ),
        "investment-memo" => (
            "投研备忘录",
            &[
                "拉取核心行情与财务基本面数据",
                "评估成长质量与同业估值位次",
                "搭建 DCF 估值并交叉核验数据与假设边界",
                "撰写结构化投资备忘录并完成证据链对账",
            ],
        ),
        "fundamental-analysis" => (
            "基本面深挖",
            &[
                "获取利润表、资产负债表与现金流量表",
                "拆解盈利能力、杠杆与现金流转化质量",
                "核对核心估值倍数与历史口径一致性",
                "汇总基本面亮点、潜在风险与证据报告",
            ],
        ),
        "earnings-analysis" => (
            "业绩拆解",
            &[
                "收集最新财报与历史分期业绩表现",
                "拆解收入增长、毛利率与费用率变化",
                "核查现金流兑现与预期偏差",
                "形成财报点评与可验证跟踪指标",
            ],
        ),
        "sector-research" => (
            "行业对标",
            &[
                "确定可比同业标的池并获取核心报价",
                "横向对比估值倍数、盈利能力与资本回报",
                "校验同业会计/币种口径与估值溢价归因",
                "输出行业对标结论与可追踪产物",
            ],
        ),
        "technical-analysis" => (
            "技术形态",
            &[
                "拉取历史 K 线并检查当前市场报价",
                "计算 SMA/EMA/RSI/MACD 与布林带信号",
                "核验量价背离与关键支撑阻力位",
                "更新图表叠加指标并总结交易观察位",
            ],
        ),
        "portfolio-analysis" => (
            "组合体检",
            &[
                "读取自选股/持仓标的清单与最新报价",
                "拉取各标的周期历史走势数据",
                "运行量化相关性、波动率与风险贡献测算",
                "校验样本对齐与极值异常并输出配置建议",
            ],
        ),
        "quant-analysis" => (
            "定量建模",
            &[
                "准备标的历史行情或财报数据集",
                "编写并执行 Python Wasm 量化/蒙特卡洛模拟",
                "发射指标卡片、对比表格与时序曲线产物",
                "核验统计显著性、NaN 边界并解释模型结论",
            ],
        ),
        _ => (
            "综合投研",
            &[
                "检索相关行情、财报或自选股数据",
                "交叉验证关键财务指标与逻辑假设",
                "核对证据一致性并输出结构化结论",
            ],
        ),
    };

    let steps = raw_titles
        .iter()
        .enumerate()
        .map(|(idx, title)| PlanStep {
            id: format!("step-{}", idx + 1),
            title: (*title).to_string(),
            status: if idx == 0 {
                PlanStepStatus::InProgress
            } else {
                PlanStepStatus::Pending
            },
            detail: if idx == 0 { sym_detail.clone() } else { None },
        })
        .collect();

    ResearchPlan {
        goal: prompt.trim().to_string(),
        task_type: Some(label.to_string()),
        steps,
    }
}

pub fn format_plan_for_prompt(plan: &ResearchPlan) -> String {
    let mut out = String::from("Preset Task Todo List (editable via `update_todo_list`):\n");
    if let Some(kind) = &plan.task_type {
        out.push_str(&format!("- Task Type: {kind}\n"));
    }
    for step in &plan.steps {
        let status = match step.status {
            PlanStepStatus::Pending => "pending",
            PlanStepStatus::InProgress => "in_progress",
            PlanStepStatus::Done => "done",
            PlanStepStatus::Skipped => "skipped",
            PlanStepStatus::Failed => "failed",
        };
        if let Some(detail) = &step.detail {
            out.push_str(&format!(
                "  * [{}] {}: {} ({})\n",
                status, step.id, step.title, detail
            ));
        } else {
            out.push_str(&format!("  * [{}] {}: {}\n", status, step.id, step.title));
        }
    }
    out
}

fn parse_step_status(raw: &str) -> PlanStepStatus {
    match raw.trim().to_lowercase().as_str() {
        "in_progress" | "running" | "active" | "doing" => PlanStepStatus::InProgress,
        "done" | "completed" | "complete" | "finished" => PlanStepStatus::Done,
        "skipped" | "skip" => PlanStepStatus::Skipped,
        "failed" | "error" => PlanStepStatus::Failed,
        _ => PlanStepStatus::Pending,
    }
}

pub async fn run_update_todo_list(
    env: Arc<ToolRuntimeEnv>,
    input: UpdateTodoListInput,
) -> Result<ToolOutput, String> {
    let cleaned_steps: Vec<TodoItemInput> = input
        .steps
        .into_iter()
        .filter(|s| !s.title.trim().is_empty())
        .collect();

    if cleaned_steps.is_empty() {
        return Err("todo list must contain at least 1 step with a non-empty title".to_string());
    }
    if cleaned_steps.len() > 12 {
        return Err("todo list cannot exceed 12 steps".to_string());
    }

    let next_steps: Vec<PlanStep> = cleaned_steps
        .into_iter()
        .enumerate()
        .map(|(idx, item)| {
            let id = item
                .id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("step-{}", idx + 1));
            let detail = item
                .detail
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            PlanStep {
                id,
                title: item.title.trim().to_string(),
                status: parse_step_status(&item.status),
                detail,
            }
        })
        .collect();

    let updated_plan = {
        let mut guard = env
            .current_plan
            .lock()
            .map_err(|_| "failed to lock current plan state".to_string())?;
        if let Some(goal) = input
            .goal
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            guard.goal = goal.to_string();
        }
        guard.steps = next_steps;
        guard.clone()
    };

    env.plan_edited_by_agent.store(true, Ordering::SeqCst);
    let _ = env
        .event_tx
        .send(AgentEvent::PlanUpdated(updated_plan.clone()));

    let done_count = updated_plan
        .steps
        .iter()
        .filter(|s| matches!(s.status, PlanStepStatus::Done | PlanStepStatus::Skipped))
        .count();
    let total_count = updated_plan.steps.len();

    Ok(ToolOutput {
        summary: format!("已更新任务清单（{done_count}/{total_count} 已完成）"),
        artifact_ids: Vec::new(),
        evidence: Vec::new(),
        structured_data: json!({
            "plan": updated_plan,
        }),
    })
}
