use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResearchSkill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub source_path: Option<String>,
}

/// 加载内置 `skills/*/SKILL.md` 及用户扩展目录 `~/.config/folio/skills/*/SKILL.md`。
#[derive(Debug, Clone, Default)]
pub struct SkillsRegistry {
    skills: Vec<ResearchSkill>,
}

impl SkillsRegistry {
    pub fn load_default(workspace_root: Option<&Path>) -> Self {
        let mut skills = Vec::new();

        // 1. 优先扫描工作区内 `skills/` 目录
        let mut candidate_dirs: Vec<PathBuf> = Vec::new();
        if let Some(root) = workspace_root {
            candidate_dirs.push(root.join("skills"));
        }
        candidate_dirs.push(PathBuf::from("skills"));

        if let Some(config_dir) = user_skills_dir() {
            candidate_dirs.push(config_dir);
        }

        let mut seen_ids = std::collections::HashSet::new();
        for dir in candidate_dirs {
            if !dir.is_dir() {
                continue;
            }
            if let Ok(entries) = std::fs::read_dir(&dir) {
                let mut paths: Vec<PathBuf> = entries
                    .filter_map(|e| e.ok().map(|ent| ent.path()))
                    .filter(|p| p.is_dir())
                    .collect();
                paths.sort();

                for skill_dir in paths {
                    let skill_md = skill_dir.join("SKILL.md");
                    if !skill_md.is_file() {
                        continue;
                    }
                    if let Ok(raw) = std::fs::read_to_string(&skill_md) {
                        let id = skill_dir
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("custom-skill")
                            .to_string();
                        if seen_ids.insert(id.clone()) {
                            skills.push(parse_skill_markdown(
                                &id,
                                &raw,
                                Some(skill_md.display().to_string()),
                            ));
                        }
                    }
                }
            }
        }

        // 若当前工作目录不在仓库根导致磁盘未找到，回退至编译期内嵌 7 套投研方法论。
        if skills.is_empty() {
            skills = builtin_embedded_skills();
        }

        Self { skills }
    }

    pub fn list(&self) -> &[ResearchSkill] {
        &self.skills
    }

    pub fn get(&self, id: &str) -> Option<&ResearchSkill> {
        self.skills.iter().find(|s| s.id == id)
    }

    /// 根据用户自然语言指令自动匹配最契合的投研方法论 Skill，通用指令返回 `None`。
    pub fn auto_route(&self, prompt: &str) -> Option<&ResearchSkill> {
        let lower = prompt.to_lowercase();
        let target_id = if lower.contains("dcf")
            || lower.contains("贴现")
            || lower.contains("折现")
            || lower.contains("内在价值")
            || lower.contains("wacc")
            || lower.contains("自由现金流估值")
        {
            Some("dcf-valuation")
        } else if lower.contains("备忘录")
            || lower.contains("memo")
            || lower.contains("深度报告")
            || lower.contains("投研报告")
            || lower.contains("投资报告")
            || lower.contains("完整分析")
        {
            Some("investment-memo")
        } else if lower.contains("蒙特卡洛")
            || lower.contains("python")
            || lower.contains("量化")
            || lower.contains("相关性")
            || lower.contains("回归")
            || lower.contains("quant")
            || lower.contains("回测")
            || lower.contains("沙箱")
        {
            Some("quant-analysis")
        } else if lower.contains("同业")
            || lower.contains("对标")
            || lower.contains("peer")
            || lower.contains("竞品")
            || lower.contains("行业")
            || lower.contains("可比公司")
            || lower.contains("横向对比")
        {
            Some("sector-research")
        } else if lower.contains("业绩")
            || lower.contains("财报季")
            || lower.contains("earnings")
            || lower.contains("季报")
            || lower.contains("预期差")
            || lower.contains("指引")
        {
            Some("earnings-analysis")
        } else if lower.contains("k线")
            || lower.contains("k 线")
            || lower.contains("技术")
            || lower.contains("均线")
            || lower.contains("rsi")
            || lower.contains("macd")
            || lower.contains("布林")
            || lower.contains("量价")
            || lower.contains("支撑")
            || lower.contains("阻力")
        {
            Some("technical-analysis")
        } else if lower.contains("组合")
            || lower.contains("持仓")
            || lower.contains("portfolio")
            || lower.contains("自选股体检")
            || lower.contains("风险暴露")
            || lower.contains("分散度")
        {
            Some("portfolio-analysis")
        } else if lower.contains("报表")
            || lower.contains("财报")
            || lower.contains("资产负债")
            || lower.contains("现金流")
            || lower.contains("利润表")
            || lower.contains("基本面")
            || lower.contains("roe")
            || lower.contains("roic")
            || lower.contains("护城河")
        {
            Some("fundamental-analysis")
        } else {
            None
        };

        target_id.and_then(|id| self.get(id))
    }
}

fn user_skills_dir() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.trim().is_empty()
    {
        return Some(PathBuf::from(xdg).join("folio").join("skills"));
    }
    std::env::var("HOME")
        .ok()
        .filter(|h| !h.trim().is_empty())
        .map(|h| {
            PathBuf::from(h)
                .join(".config")
                .join("folio")
                .join("skills")
        })
}

fn parse_skill_markdown(id: &str, raw: &str, source_path: Option<String>) -> ResearchSkill {
    let mut name = id.replace('-', " ");
    let mut description = String::new();
    let mut body = raw.trim().to_string();

    if let Some(after_start) = raw.strip_prefix("---")
        && let Some(end_idx) = after_start.find("\n---")
    {
        let frontmatter = &after_start[..end_idx];
        body = after_start[end_idx + 4..].trim().to_string();
        for line in frontmatter.lines() {
            if let Some((k, v)) = line.split_once(':') {
                let key = k.trim();
                let val = v.trim().trim_matches('"').trim_matches('\'');
                match key {
                    "name" if !val.is_empty() => name = val.to_string(),
                    "description" if !val.is_empty() => description = val.to_string(),
                    _ => {}
                }
            }
        }
    }

    if description.is_empty() {
        description = body
            .lines()
            .find(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .unwrap_or("Structured investment research methodology")
            .trim()
            .to_string();
    }

    ResearchSkill {
        id: id.to_string(),
        name,
        description,
        instructions: body,
        source_path,
    }
}

fn builtin_embedded_skills() -> Vec<ResearchSkill> {
    vec![
        parse_skill_markdown(
            "fundamental-analysis",
            include_str!("../../../skills/fundamental-analysis/SKILL.md"),
            None,
        ),
        parse_skill_markdown(
            "technical-analysis",
            include_str!("../../../skills/technical-analysis/SKILL.md"),
            None,
        ),
        parse_skill_markdown(
            "dcf-valuation",
            include_str!("../../../skills/dcf-valuation/SKILL.md"),
            None,
        ),
        parse_skill_markdown(
            "earnings-analysis",
            include_str!("../../../skills/earnings-analysis/SKILL.md"),
            None,
        ),
        parse_skill_markdown(
            "sector-research",
            include_str!("../../../skills/sector-research/SKILL.md"),
            None,
        ),
        parse_skill_markdown(
            "portfolio-analysis",
            include_str!("../../../skills/portfolio-analysis/SKILL.md"),
            None,
        ),
        parse_skill_markdown(
            "investment-memo",
            include_str!("../../../skills/investment-memo/SKILL.md"),
            None,
        ),
        parse_skill_markdown(
            "quant-analysis",
            include_str!("../../../skills/quant-analysis/SKILL.md"),
            None,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::SkillsRegistry;

    #[test]
    fn auto_route_matches_domain_prompts_and_skips_generic_queries() {
        let reg = SkillsRegistry::load_default(None);

        assert_eq!(
            reg.auto_route("请用 DCF 和 WACC 敏感性测算 NVDA 内在价值")
                .map(|s| s.id.as_str()),
            Some("dcf-valuation")
        );
        assert_eq!(
            reg.auto_route("帮我写一份 AAPL 的深度投研报告与投资备忘录")
                .map(|s| s.id.as_str()),
            Some("investment-memo")
        );
        assert_eq!(
            reg.auto_route("用 Python 蒙特卡洛运行相关性与量化回测")
                .map(|s| s.id.as_str()),
            Some("quant-analysis")
        );
        assert_eq!(
            reg.auto_route("横向对比 NVDA 与 AMD、TSM 的同业估值")
                .map(|s| s.id.as_str()),
            Some("sector-research")
        );
        assert_eq!(
            reg.auto_route("拆解最新季报业绩与利润率指引")
                .map(|s| s.id.as_str()),
            Some("earnings-analysis")
        );
        assert_eq!(
            reg.auto_route("查看近期 K线、MACD 与 RSI 量价技术形态")
                .map(|s| s.id.as_str()),
            Some("technical-analysis")
        );
        assert_eq!(
            reg.auto_route("体检我的自选股持仓组合风险暴露")
                .map(|s| s.id.as_str()),
            Some("portfolio-analysis")
        );
        assert_eq!(
            reg.auto_route("分析三大财务报表、ROE 与自由现金流质量")
                .map(|s| s.id.as_str()),
            Some("fundamental-analysis")
        );
        assert!(reg.auto_route("今天 NVDA 现价是多少").is_none());
    }
}
