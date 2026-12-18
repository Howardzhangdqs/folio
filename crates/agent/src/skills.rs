use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResearchSkill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub source_path: Option<String>,
    #[serde(default)]
    pub triggers: Vec<String>,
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

        // 若当前工作目录不在仓库根导致磁盘未找到，回退至编译期内嵌 8 套投研方法论。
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

    /// 根据用户指令多标签加权评分，返回最匹配的最多 `max_skills` 个投研方法论（支持复合任务协同与用户扩展 Skill）。
    pub fn route_multi(&self, prompt: &str, max_skills: usize) -> Vec<&ResearchSkill> {
        if max_skills == 0 || prompt.trim().is_empty() {
            return Vec::new();
        }
        let lower = prompt.to_lowercase();
        let mut scored: Vec<(u32, usize, &ResearchSkill)> = Vec::new();

        for (idx, skill) in self.skills.iter().enumerate() {
            let mut score = 0u32;

            // 1. 内置领域加权关键词表
            for (kw, weight) in builtin_skill_keywords(&skill.id) {
                if lower.contains(kw) {
                    score += *weight;
                }
            }

            // 2. Frontmatter 显式声明的 triggers/keywords（兼容 ~/.config/folio/skills 自定义扩展）
            for trig in &skill.triggers {
                let t = trig.trim().to_lowercase();
                if t.len() >= 2 && lower.contains(&t) {
                    score += 12;
                }
            }

            // 3. 若用户显式点名自定义 Skill 的 id 或 name
            let norm_id = skill.id.to_lowercase();
            let norm_name = skill.name.to_lowercase();
            if lower.contains(&norm_id) || (norm_name.len() >= 3 && lower.contains(&norm_name)) {
                score += 20;
            }

            // 阈值过滤：仅命中足够显著的领域信号才注入，简单报价查询不触发方法论。
            if score >= 10 {
                scored.push((score, idx, skill));
            }
        }

        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        scored
            .into_iter()
            .take(max_skills)
            .map(|(_, _, s)| s)
            .collect()
    }

    /// 根据用户自然语言指令自动匹配最契合的投研方法论 Skill，通用指令返回 `None`。
    pub fn auto_route(&self, prompt: &str) -> Option<&ResearchSkill> {
        self.route_multi(prompt, 1).into_iter().next()
    }
}

/// 供 `todo_tools` 共享的主任务类型推断，确保与 Skill 路由同源一致。
pub(crate) fn infer_primary_skill_id(prompt: &str) -> &'static str {
    let lower = prompt.to_lowercase();
    let candidates = [
        "dcf-valuation",
        "investment-memo",
        "quant-analysis",
        "sector-research",
        "earnings-analysis",
        "technical-analysis",
        "portfolio-analysis",
        "fundamental-analysis",
    ];
    let mut best_id = "general";
    let mut best_score = 0u32;
    for id in candidates {
        let mut score = 0u32;
        for (kw, weight) in builtin_skill_keywords(id) {
            if lower.contains(kw) {
                score += *weight;
            }
        }
        if score >= 10 && score > best_score {
            best_score = score;
            best_id = id;
        }
    }
    best_id
}

fn builtin_skill_keywords(skill_id: &str) -> &'static [(&'static str, u32)] {
    match skill_id {
        "dcf-valuation" => &[
            ("dcf", 16),
            ("wacc", 14),
            ("内在价值", 14),
            ("自由现金流估值", 16),
            ("贴现", 12),
            ("折现", 12),
            ("敏感性", 6),
        ],
        "investment-memo" => &[
            ("备忘录", 16),
            ("memo", 15),
            ("深度投研报告", 18),
            ("深度报告", 14),
            ("投研报告", 14),
            ("投资报告", 14),
            ("完整分析", 12),
        ],
        "quant-analysis" => &[
            ("蒙特卡洛", 16),
            ("python", 15),
            ("quant", 14),
            ("量化", 14),
            ("相关性", 12),
            ("回归", 12),
            ("回测", 14),
            ("沙箱", 12),
            ("分布", 6),
        ],
        "sector-research" => &[
            ("同业", 14),
            ("可比公司", 15),
            ("横向对比", 15),
            ("peer", 14),
            ("竞品", 13),
            ("对标", 11),
            ("行业", 10),
        ],
        "earnings-analysis" => &[
            ("业绩", 13),
            ("财报季", 15),
            ("earnings", 15),
            ("季报", 14),
            ("预期差", 14),
            ("指引", 11),
        ],
        "technical-analysis" => &[
            ("k线", 15),
            ("k 线", 15),
            ("macd", 15),
            ("rsi", 14),
            ("均线", 13),
            ("布林", 14),
            ("量价", 13),
            ("技术形态", 14),
            ("技术面", 14),
            ("技术", 10),
            ("支撑", 10),
            ("阻力", 10),
        ],
        "portfolio-analysis" => &[
            ("自选股体检", 16),
            ("持仓", 14),
            ("portfolio", 15),
            ("组合", 13),
            ("风险暴露", 14),
            ("分散度", 14),
        ],
        "fundamental-analysis" => &[
            ("三大财务报表", 16),
            ("财务报表", 14),
            ("资产负债", 13),
            ("现金流", 10),
            ("利润表", 13),
            ("基本面", 13),
            ("roe", 12),
            ("roic", 12),
            ("护城河", 12),
            ("报表", 10),
            ("财报", 10),
        ],
        _ => &[],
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

pub(crate) fn parse_skill_markdown(
    id: &str,
    raw: &str,
    source_path: Option<String>,
) -> ResearchSkill {
    let mut name = id.replace('-', " ");
    let mut description = String::new();
    let mut triggers = Vec::new();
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
                    "triggers" | "keywords" if !val.is_empty() => {
                        for tok in val
                            .trim_matches(|c| c == '[' || c == ']')
                            .split([',', '，'])
                        {
                            let clean = tok.trim().trim_matches('"').trim_matches('\'');
                            if !clean.is_empty() {
                                triggers.push(clean.to_string());
                            }
                        }
                    }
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
        triggers,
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
    use super::{SkillsRegistry, parse_skill_markdown};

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

    #[test]
    fn multi_route_combines_quant_and_dcf_and_matches_custom_triggers() {
        let reg = SkillsRegistry::load_default(None);
        let multi = reg.route_multi("用 Python 蒙特卡洛对 AAPL 做 DCF 内在价值分布模拟", 2);
        let ids: Vec<&str> = multi.iter().map(|s| s.id.as_str()).collect();
        assert!(ids.contains(&"quant-analysis"), "got {ids:?}");
        assert!(ids.contains(&"dcf-valuation"), "got {ids:?}");

        let custom = parse_skill_markdown(
            "macro-rates",
            "---\nname: Macro Rates\ndescription: 美债收益率与降息路径研究\ntriggers: 美债, 降息, 美联储\n---\n# Macro\n1. Check yields.",
            None,
        );
        let custom_reg = SkillsRegistry {
            skills: vec![custom],
        };
        assert_eq!(
            custom_reg
                .auto_route("评估美联储降息对高估值科技股影响")
                .map(|s| s.id.as_str()),
            Some("macro-rates")
        );
    }
}
