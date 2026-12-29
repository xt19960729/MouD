//! Control edges are evaluated by Tide. A model may select candidates, never add edges or commands.
use super::{NodeResult, Stage, Status, Step};
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Control {
    #[default]
    Task,
    Merge,
    Condition {
        op: Operator,
        value: String,
        yes: String,
        no: String,
    },
    Supervisor,
    Revision {
        target: String,
        limit: usize,
    },
}
impl Control {
    pub fn local(&self) -> bool {
        matches!(self, Self::Condition { .. } | Self::Merge)
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Operator {
    Contains,
    Excludes,
    Equals,
    Prefix,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Attempt {
    pub text: String,
    pub feedback: String,
}

fn children<T>(steps: &[Step<T>], i: usize) -> Vec<usize> {
    steps
        .iter()
        .enumerate()
        .filter(|(_, s)| s.inputs.contains(&steps[i].id))
        .map(|(j, _)| j)
        .collect()
}
// Only an exclusive chain can be rewound: no off-path consumer can see a rejected draft.
fn chain<T>(steps: &[Step<T>], i: usize, target: &str) -> Result<Vec<usize>, String> {
    let mut path = vec![i];
    let mut at = i;
    loop {
        let [parent] = steps[at].inputs.as_slice() else {
            return Err("打回路径必须是单条串行链，评审只能有一个直接上游。".into());
        };
        at = steps
            .iter()
            .position(|s| &s.id == parent)
            .ok_or("打回路径无效。")?;
        if !matches!(steps[at].control, Control::Task) || children(steps, at).len() != 1 {
            return Err("打回路径上的普通角色不能另接其他出口或嵌套控制节点。".into());
        }
        path.push(at);
        if steps[at].id == target {
            return Ok(path);
        }
    }
}
pub fn validate<T>(steps: &[Step<T>]) -> Result<(), String> {
    for (i, s) in steps.iter().enumerate() {
        let out = children(steps, i);
        let fail = |text: &str| format!("节点 #{}：{text}", i + 1);
        match &s.control {
            Control::Task => (),
            Control::Merge => {
                if !out.is_empty() || s.inputs.is_empty() || s.review {
                    return Err(fail(
                        "本地合并只可用作最终节点，请连接上游，在上游设置人工确认。",
                    ));
                }
            }
            Control::Condition { value, yes, no, .. } => {
                if value.trim().is_empty() || value.chars().count() > 500 {
                    return Err(fail("判断文本需要 1 至 500 字。"));
                }
                if out.len() != 2
                    || yes == no
                    || !out
                        .iter()
                        .all(|&j| &steps[j].id == yes || &steps[j].id == no)
                {
                    return Err(fail("请连接两个不同的出口并指定满足和不满足的去向。"));
                }
                if s.review {
                    return Err(fail("条件节点不生成内容，请在上游角色开启人工确认。"));
                }
            }
            Control::Supervisor => {
                if out.len() < 2 {
                    return Err(fail("调度主管至少需要两个候选角色。"));
                }
            }
            Control::Revision { target, limit } => {
                if !(1..=5).contains(limit) {
                    return Err(fail("自动打回次数必须在 1 至 5 之间。"));
                }
                chain(steps, i, target).map_err(|e| fail(&e))?;
            }
        }
        if matches!(s.control, Control::Condition { .. } | Control::Supervisor)
            && out.iter().any(|&j| steps[j].inputs.len() != 1)
        {
            return Err(fail("候选节点只能直接接收此处分流，请在下一层汇合。"));
        }
    }
    Ok(())
}
pub fn instructions(
    stages: &[Stage],
    i: usize,
    n: &NodeResult,
    prompt: &mut String,
    detail_budget: usize,
    shortened: &mut Vec<String>,
) {
    if let Some(prev) = n.attempts.last() {
        if n.revising {
            prompt.push_str(&format!(
                "\n上一版输出（仅为参考）：\n{}\n评审反馈：{}\n请据此输出修改后的完整版本。\n",
                prev.text, prev.feedback
            ));
        } else {
            prompt.push_str(&format!(
                "\n本次是第 {} 轮评审或交付，上一轮评审意见：{}\n",
                n.attempts.len() + 1,
                prev.feedback
            ));
        }
    }
    match &stages[i].control {
        Control::Supervisor => {
            prompt.push_str("\n本节点负责调度，不代替候选角色完成任务。根据用户需求与上游输出只选必要的一个或多个候选，把工作安排写在正文中。候选编号与职责：\n");
            let candidates = children(stages, i);
            for &j in &candidates {
                let stage = &stages[j];
                let r = &stage.role;
                if r.duty.chars().count() > detail_budget
                    || stage.note.chars().count() > detail_budget / 2
                {
                    shortened.push(format!("#{} 候选职责或要求", j + 1));
                }
                prompt.push_str(&format!(
                    "#{} {}：{} {}\n",
                    j + 1,
                    r.name,
                    super::compact_context(&r.duty, detail_budget),
                    super::compact_context(&stage.note, detail_budget / 2)
                ));
            }
            prompt.push_str(&format!(
                "最后一行必须单独输出 JSON，字段 select 是非空候选编号数组，只能使用以上编号，不要代码围栏。示例（按实际需要选择编号）：{{\"select\":[{}]}}\n",
                candidates[0] + 1
            ));
        }
        Control::Revision { limit, .. } => {
            prompt.push_str(&format!(
                "\n你是评审。根据用户目标审查上游成果。已打回 {} / {} 次。通过时正文给出可交付的完整结果，末行单独输出 {{\"pass\":true}}；不通过时正文说明原因，末行单独输出 {{\"pass\":false,\"feedback\":\"给作者的具体修改意见\"}}。必须有正文和末行 JSON，不要代码围栏。\n",
                n.attempts.len(),limit
            ));
        }
        _ => (),
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Picks {
    select: Vec<usize>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Verdict {
    pass: bool,
    feedback: Option<String>,
}
fn split(text: &str) -> Result<(&str, &str), String> {
    text.trim()
        .rsplit_once('\n')
        .filter(|(body, _)| !body.trim().is_empty())
        .ok_or_else(|| "缺少正文或末行 JSON，已停止分派。".into())
}
// Parse before publishing results. Malformed decisions never silently call every candidate.
pub fn resolve(stages: &[Stage], nodes: &mut [NodeResult], i: usize) -> Result<(), String> {
    let n = &mut nodes[i];
    match &stages[i].control {
        Control::Supervisor => {
            let (body, line) = split(&n.text)?;
            let picks: Picks =
                serde_json::from_str(line).map_err(|_| "主管末行需为 {\"select\":[候选编号]}。")?;
            let out = children(stages, i);
            let mut selected = vec![];
            for number in picks.select {
                let j = number
                    .checked_sub(1)
                    .filter(|j| out.contains(j))
                    .ok_or("主管选中了未连接的编号，未分派。")?;
                if selected.contains(&stages[j].id) {
                    return Err("主管返回了重复的候选编号。".into());
                }
                selected.push(stages[j].id.clone());
            }
            if selected.is_empty() {
                return Err("主管未选择任何角色。".into());
            }
            n.text = body.trim().into();
            n.selected = selected;
            n.decision = "主管已分派".into();
        }
        Control::Revision { target, limit } => {
            let (body, line) = split(&n.text)?;
            let v: Verdict =
                serde_json::from_str(line).map_err(|_| "评审末行需为包含 pass 布尔值的 JSON。")?;
            let body = body.trim().to_string();
            if !v.pass {
                let feedback = v
                    .feedback
                    .filter(|v| !v.trim().is_empty() && v.chars().count() <= 4000)
                    .ok_or("评审不通过时需要 1 至 4000 字的 feedback 修改意见。")?;
                if n.attempts.len() >= *limit {
                    return Err(format!(
                        "已达 {limit} 次打回上限，未放行。最后意见：{feedback}"
                    ));
                }
                let path = chain(stages, i, target)?;
                n.text = body;
                for j in path {
                    let old = std::mem::take(&mut nodes[j]);
                    let mut attempts = old.attempts;
                    attempts.push(Attempt {
                        text: old.text,
                        feedback: feedback.clone(),
                    });
                    nodes[j] = NodeResult {
                        attempts,
                        deliveries: old.deliveries,
                        instruction: old.instruction,
                        revising: stages[j].id == *target,
                        ..Default::default()
                    };
                }
                return Ok(());
            }
            n.text = body;
            n.decision = "评审通过".into();
        }
        _ => (),
    }
    n.status = if stages[i].review {
        Status::Review
    } else {
        Status::Done
    };
    Ok(())
}
// Resolve cheap local gates and propagate skipped paths to a fixed point, even for unsorted DAGs.
pub fn ready(stages: &[Stage], nodes: &mut [NodeResult], question: &str) -> Vec<usize> {
    loop {
        let mut changed = false;
        let mut ready = vec![];
        for (i, s) in stages.iter().enumerate() {
            if nodes[i].status != Status::Waiting {
                continue;
            }
            let parents = s
                .inputs
                .iter()
                .map(|id| stages.iter().position(|p| p.id == *id).unwrap())
                .collect::<Vec<_>>();
            if !parents
                .iter()
                .all(|&j| matches!(nodes[j].status, Status::Done | Status::Skipped))
            {
                continue;
            }
            let live = parents
                .iter()
                .copied()
                .filter(|&j| {
                    nodes[j].status == Status::Done
                        && (nodes[j].selected.is_empty() || nodes[j].selected.contains(&s.id))
                })
                .collect::<Vec<_>>();
            if !parents.is_empty() && live.is_empty() {
                nodes[i].status = Status::Skipped;
                changed = true;
                continue;
            }
            if matches!(s.control, Control::Merge) {
                // A terminal-only operation: never send the assembled transcript
                // to another model, and never expand nested merge graphs.
                let text = if live.len() == 1 {
                    nodes[live[0]].text.clone()
                } else {
                    live.iter()
                        .map(|&j| {
                            format!(
                                "### #{} · {}\n\n{}",
                                j + 1,
                                stages[j].role.name,
                                nodes[j].text
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n\n")
                };
                nodes[i].text = text;
                nodes[i].decision = format!("本地合并 {} 路 · 未调用模型", live.len());
                nodes[i].status = Status::Done;
                changed = true;
            } else if let Control::Condition { op, value, yes, no } = &s.control {
                let text = if live.is_empty() {
                    question.to_owned()
                } else {
                    live.iter()
                        .map(|&j| nodes[j].text.as_str())
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                let input = text.trim().to_lowercase();
                let value = value.trim().to_lowercase();
                let hit = match op {
                    Operator::Contains => input.contains(&value),
                    Operator::Excludes => !input.contains(&value),
                    Operator::Equals => input == value,
                    Operator::Prefix => input.starts_with(&value),
                };
                let n = &mut nodes[i];
                n.text = text;
                n.status = Status::Done;
                n.selected = vec![if hit { yes } else { no }.clone()];
                n.decision = if hit {
                    "条件满足"
                } else {
                    "条件不满足"
                }
                .into();
                changed = true;
            } else {
                ready.push(i)
            }
        }
        if !changed {
            return ready;
        }
    }
}
