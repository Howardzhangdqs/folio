use std::sync::Arc;
use std::sync::atomic::Ordering;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use crate::events::{AgentEvent, PlanStep, PlanStepStatus, ResearchPlan};
use crate::models::ToolOutput;
use crate::tools::ToolRuntimeEnv;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TodoItemInput {
    #[serde(default)]
    pub id: Option<String>,
    pub title: String,
    pub status: String,
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateTodoListInput {
    #[serde(default)]
    pub goal: Option<String>,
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
        .unwrap_or_else(|| infer_task_type_from_prompt(prompt));

    let sym_detail = active_symbol.map(|s| format!("标的：{s}"));

    let (label, raw_titles): (&str, &[&str]) = match task_key {
        "dcf-valuation" => (
            "DCF 估值",
            &[
                "收集实时报价与自由现金流底座数据",
                "测算历史增速与资本结构假设",
                "执行两阶段 DCF 估值与 WACC 敏感性分析",
                "整理估值结论与安全边际摘要",
            ],
        ),
        "investment-memo" => (
            "投研备忘录",
            &[
                "拉取核心行情与财务基本面数据",
                "评估成长质量与同业估值位次",
                "搭建 DCF 估值与风险边界检验",
                "撰写结构化投资备忘录并绑定证据链",
            ],
        ),
        "fundamental-analysis" => (
            "基本面深挖",
            &[
                "获取利润表、资产负债表与现金流量表",
                "拆解盈利能力、杠杆与现金流转化质量",
                "核对核心估值倍数与历史变化趋势",
                "汇总基本面亮点、口径差异与潜在风险",
            ],
        ),
        "earnings-analysis" => (
            "业绩拆解",
            &[
                "收集最新财报与历史分期业绩表现",
                "拆解收入增长、毛利率与费用率变化",
                "核查现金流兑现与管理层/市场预期偏差",
                "形成财报点评与后续跟踪指标",
            ],
        ),
        "sector-research" => (
            "行业对标",
            &[
                "确定可比同业标的池并获取核心报价",
                "横向对比估值倍数、盈利能力与资本回报",
                "梳理行业竞争格局与相对估值溢价原因",
                "输出行业对标结论与可追踪产物",
            ],
        ),
        "technical-analysis" => (
            "技术形态",
            &[
                "拉取历史 K 线并检查当前市场报价",
                "计算 SMA/EMA/RSI/MACD 与布林带信号",
                "识别趋势结构、成交量配合与关键支撑阻力位",
                "更新图表叠加指标并总结交易观察位",
            ],
        ),
        "portfolio-analysis" => (
            "组合体检",
            &[
                "读取自选股/持仓标的清单与最新报价",
                "拉取各标的周期历史走势数据",
                "运行量化相关性、波动率与风险贡献测算",
                "输出组合配置建议与风险暴露提示",
            ],
        ),
        "quant-analysis" => (
            "定量建模",
            &[
                "准备标的历史行情或财报数据集",
                "编写并执行 Python Wasm 量化/蒙特卡洛模拟",
                "发射指标卡片、对比表格与时序曲线产物",
                "校验统计显著性并解释量化模型结论",
            ],
        ),
        _ => (
            "综合投研",
            &[
                "检索相关行情、财报或自选股数据",
                "交叉验证关键财务指标与逻辑假设",
                "综合分析数据结果并输出结构化结论",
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

fn infer_task_type_from_prompt(prompt: &str) -> &'static str {
    let lower = prompt.to_lowercase();
    if lower.contains("dcf") || lower.contains("贴现") || lower.contains("内在价值") {
        "dcf-valuation"
    } else if lower.contains("备忘录") || lower.contains("memo") || lower.contains("深度报告")
    {
        "investment-memo"
    } else if lower.contains("蒙特卡洛")
        || lower.contains("python")
        || lower.contains("量化")
        || lower.contains("相关性")
        || lower.contains("回归")
        || lower.contains("quant")
    {
        "quant-analysis"
    } else if lower.contains("同业")
        || lower.contains("对标")
        || lower.contains("peer")
        || lower.contains("竞品")
        || lower.contains("行业")
    {
        "sector-research"
    } else if lower.contains("业绩") || lower.contains("财报季") || lower.contains("earnings")
    {
        "earnings-analysis"
    } else if lower.contains("k线")
        || lower.contains("k 线")
        || lower.contains("技术")
        || lower.contains("均线")
        || lower.contains("rsi")
        || lower.contains("macd")
        || lower.contains("量价")
    {
        "technical-analysis"
    } else if lower.contains("组合") || lower.contains("持仓") || lower.contains("portfolio") {
        "portfolio-analysis"
    } else if lower.contains("报表")
        || lower.contains("资产负债")
        || lower.contains("现金流")
        || lower.contains("利润表")
        || lower.contains("基本面")
    {
        "fundamental-analysis"
    } else {
        "general"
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
