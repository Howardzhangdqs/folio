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
