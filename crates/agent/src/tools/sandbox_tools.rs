use std::sync::Arc;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use folio_sandbox::{
    KernelReleaseReason, SandboxError, SandboxRunResult, WorkspaceSandboxBridge, validate_symbol,
};
use folio_storage::ArtifactKind;

use crate::events::{AgentEvent, ApprovalDecision, ApprovalRequest};
use crate::models::{ToolOutput, WorkspaceCommand};
use crate::tools::ToolRuntimeEnv;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RunPythonAnalysisInput {
    /// 分析产物标题（例如 "NVDA 蒙特卡洛 DCF 敏感性分析"）
    pub title: String,
    /// 可选关联股票代码（例如 "NVDA"）
    pub symbol: Option<String>,
    /// 待在隔离 Wasm Python 沙箱执行的源码（内置 `folio` 模块与 numpy/scipy/pandas）
    pub code: String,
    /// 简短说明此次定量计算的目的（若开启审批将呈现给用户）
    pub rationale: Option<String>,
    /// 是否将结果持久化为 QuantAnalysis 研究产物；不传则在调用了 `folio.emit_*` 时自动保存
    #[serde(default)]
    pub save_artifact: Option<bool>,
    /// 是否在执行本次代码前显式释放并重建本会话 Python 内核（清空先前所有内存变量）
    #[serde(default)]
    pub reset_kernel: Option<bool>,
}

/// 在当前对话绑定的持久化隔离 Python 内核中执行定量分析脚本，并按需保存为 `QuantAnalysis` 产物。
pub async fn run_python_analysis(
    env: Arc<ToolRuntimeEnv>,
    input: RunPythonAnalysisInput,
) -> Result<ToolOutput, String> {
    let title = input.title.trim();
    if title.is_empty() {
        return Err("`title` cannot be empty".to_string());
    }
    if input.code.trim().is_empty() {
        return Err("`code` cannot be empty".to_string());
    }

    let normalized_symbol = match input
        .symbol
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(validate_symbol(raw)?.as_str().to_string()),
        None => None,
    };

    if env.sandbox.config().require_approval {
        let preview_code: String = input.code.chars().take(600).collect();
        let req = ApprovalRequest {
            approval_id: Uuid::new_v4().to_string(),
            tool_name: "run_python_analysis".to_string(),
            reason: input
                .rationale
                .clone()
                .unwrap_or_else(|| format!("Confirm Python sandbox execution for `{title}`")),
            preview_args: json!({
                "title": title,
                "symbol": normalized_symbol,
                "reset_kernel": input.reset_kernel.unwrap_or(false),
                "code_preview": preview_code,
            }),
        };
        let _ = env
            .event_tx
            .send(AgentEvent::ApprovalRequested(req.clone()));
        if env.approval_gate.request_approval(req).await == ApprovalDecision::Deny {
            return Err("Python sandbox execution denied by user approval policy".to_string());
        }
    }

    if input.reset_kernel == Some(true) {
        let _ = env.sandbox.release_session_kernel(
            &env.kernel_session_id,
            KernelReleaseReason::ManualUserRelease,
            "Agent explicitly requested `reset_kernel=true` before execution",
        );
    }

    let bridge = Arc::new(WorkspaceSandboxBridge::new(
        Arc::clone(&env.finance),
        env.storage.clone(),
    ));

    let res = match env
        .sandbox
        .run_in_session(
            &env.kernel_session_id,
            &input.code,
            bridge,
            env.cancel.clone(),
        )
        .await
    {
        Ok(ok) => ok,
        Err(SandboxError::ScriptFailed { exit_code, stderr }) => {
            let snap = env.sandbox.kernel_snapshot(&env.kernel_session_id);
            let var_names: Vec<String> = snap.variables.iter().map(|v| v.name.clone()).collect();
            return Err(format!(
                "Python 脚本执行失败 (exit={exit_code}):\n{stderr}\n\n[持久化内核状态] 当前会话内核仍然存活（{} 个变量仍在内存中: {}），可直接修复代码后重试，无需重新拉取或重算已有数据。",
                var_names.len(),
                if var_names.is_empty() {
                    "暂无".to_string()
                } else {
                    var_names.join(", ")
                }
            ));
        }
        Err(
            err @ (SandboxError::Timeout(_) | SandboxError::Cancelled | SandboxError::Trapped(_)),
        ) => {
            return Err(format!(
                "{err}\n\n[SYSTEM NOTICE — Python 内核已释放] 本会话持久化 Python 内核因异常终止已被释放，先前的内存变量已清空；下一次调用将启动全新的干净内核。"
            ));
        }
        Err(err) => return Err(err.to_string()),
    };

    let should_save = should_save_python_artifact(input.save_artifact);

    let mut artifact_ids = Vec::new();
    if should_save {
        let markdown_body = build_quant_markdown(title, &input, &res);

        let content_json = json!({
            "title": title,
            "symbol": normalized_symbol,
            "rationale": input.rationale,
            "cell_index": res.cell_index,
            "duration_ms": res.duration_ms,
            "rpc_calls_used": res.rpc_calls_used,
            "inherited_evidence_count": res.inherited_evidence_count,
            "stdout": res.stdout,
            "stderr": res.stderr,
            "code": input.code,
            "metrics": res.metrics,
            "tables": res.tables,
            "series": res.series,
            "kernel_state": res.kernel_state,
            "evidence_count": res.evidence.len(),
        });

        let artifact_id = env
            .persist_artifact(
                normalized_symbol.as_deref(),
                ArtifactKind::QuantAnalysis,
                title,
                content_json,
                Some(markdown_body),
                &res.evidence,
            )
            .await?;

        let _ = env.workspace_tx.send(WorkspaceCommand::OpenArtifact {
            artifact_id: artifact_id.clone(),
            title: title.to_string(),
        });
        artifact_ids.push(artifact_id);
    }

    // 为控制上下文体积，仅回传摘要指标、截断后 stdout 与前 20 行表格样本
    let stdout_preview = truncate_chars(&res.stdout, 3500);
    let compact_tables: Vec<Value> = res
        .tables
        .iter()
        .map(|t| {
            json!({
                "title": t.title,
                "columns": t.columns,
                "total_rows": t.total_rows,
                "sample_rows": t.rows.iter().take(20).cloned().collect::<Vec<_>>(),
            })
        })
        .collect();
    let compact_series: Vec<Value> = res
        .series
        .iter()
        .map(|s| {
            json!({
                "title": s.title,
                "points": s.x_labels.len(),
                "series_names": s.series.keys().cloned().collect::<Vec<_>>(),
            })
        })
        .collect();

    let compact_kernel_state = res.kernel_state.as_ref().map(|ks| {
        let used_mb = ((ks.memory_bytes as f64 / (1024.0 * 1024.0)) * 10.0).round() / 10.0;
        json!({
            "session_id": ks.session_id,
            "alive": ks.alive,
            "cell_index": ks.cell_index,
            "memory_mb": used_mb,
            "memory_limit_mb": ks.memory_limit_mb,
            "warning": ks.warning,
            "variables": ks.variables,
        })
    });

    let system_notice = if res.kernel_closed_by_script {
        Some(
            "[SYSTEM NOTICE] 脚本内已显式调用 `folio.close()`，当前会话 Python 内核及全部内存变量已释放。后续如需定量计算将自动新建空内核。"
                .to_string(),
        )
    } else {
        None
    };

    let artifact_note = if let Some(aid) = artifact_ids.first() {
        format!("Saved QuantAnalysis artifact `{aid}`.")
    } else {
        "Intermediate cell result kept in kernel memory (no new artifact saved).".to_string()
    };

    let live_var_count = res
        .kernel_state
        .as_ref()
        .map(|ks| ks.variables.len())
        .unwrap_or(0);

    let summary = format!(
        "Python kernel cell #{} finished `{}` in {}ms (RPC: {}, inherited evidence: {}, live vars: {}, kernel_alive: {}). {}",
        res.cell_index,
        title,
        res.duration_ms,
        res.rpc_calls_used,
        res.inherited_evidence_count,
        live_var_count,
        !res.kernel_closed_by_script,
        artifact_note
    );

    Ok(ToolOutput {
        summary,
        artifact_ids,
        evidence: res.evidence,
        structured_data: json!({
            "cell_index": res.cell_index,
            "duration_ms": res.duration_ms,
            "rpc_calls_used": res.rpc_calls_used,
            "inherited_evidence_count": res.inherited_evidence_count,
            "stdout": stdout_preview,
            "metrics": res.metrics,
            "tables": compact_tables,
            "series_meta": compact_series,
            "kernel_state": compact_kernel_state,
            "system_notice": system_notice,
        }),
    })
}

fn build_quant_markdown(
    title: &str,
    input: &RunPythonAnalysisInput,
    res: &SandboxRunResult,
) -> String {
    let mut md = format!("# {title}\n\n");
    if let Some(rationale) = input.rationale.as_deref().filter(|s| !s.trim().is_empty()) {
        md.push_str(&format!("> {rationale}\n\n"));
    }
    md.push_str(&format!(
        "- 持久内核 Cell: `#{}` | 沙箱耗时: `{} ms` | 宿主 RPC 取数: `{}` 次 | 溯源证据: `{}` 条\n\n",
        res.cell_index,
        res.duration_ms,
        res.rpc_calls_used,
        res.evidence.len()
    ));

    if !res.metrics.is_empty() {
        md.push_str("## 核心指标摘要\n\n");
        for m in &res.metrics {
            md.push_str(&format!(
                "### {}\n\n| 指标 | 数值 |\n| --- | --- |\n",
                m.title
            ));
            for (k, v) in &m.data {
                md.push_str(&format!("| {k} | `{v}` |\n"));
            }
            md.push('\n');
        }
    }

    if !res.stdout.trim().is_empty() {
        md.push_str("## 标准输出日志\n\n```text\n");
        md.push_str(&truncate_chars(res.stdout.trim(), 6000));
        md.push_str("\n```\n\n");
    }

    md.push_str("## 执行源码\n\n```python\n");
    md.push_str(input.code.trim());
    md.push_str("\n```\n");
    md
}

fn should_save_python_artifact(save_artifact: Option<bool>) -> bool {
    save_artifact.unwrap_or(true)
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars).collect();
    out.push_str("\n...[truncated]");
    out
}

#[cfg(test)]
mod tests {
    use super::should_save_python_artifact;

    #[test]
    fn python_artifact_saves_by_default_unless_opted_out() {
        assert!(should_save_python_artifact(None));
        assert!(should_save_python_artifact(Some(true)));
        assert!(!should_save_python_artifact(Some(false)));
    }
}
