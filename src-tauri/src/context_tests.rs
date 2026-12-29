use super::*;
use crate::agents::Access;
use crate::catalog::Catalog;
use std::fs;

// Build actual chat messages but never invoke an agent in unit tests.
fn scenario(count: usize, mode: ContextMode) -> (Snapshot, Vec<Message>) {
    let lib = Library::example(Agent::Codex);
    let mut prototype = lib.flows[0].steps[0].clone();
    prototype.role = "plan".into();
    let mut stages: Vec<Stage> = (0..=count)
        .map(|i| {
            let mut v = serde_json::to_value(&prototype).unwrap();
            v["role"] = serde_json::to_value(&lib.roles[i.min(2)]).unwrap();
            v["id"] = serde_json::json!(format!("s{i}"));
            serde_json::from_value(v).unwrap()
        })
        .collect();
    stages[count].inputs = (0..count).map(|i| format!("s{i}")).collect();
    let messages = vec![
        Message {
            role: "user".into(),
            text: "只保留本轮原始目标：K41".into(),
            files: vec![],
            progress: Default::default(),
            agent: None,
            nodes: vec![],
            pending: false,
            error: None,
        },
        Message {
            role: "assistant".into(),
            text: String::new(),
            files: vec![],
            progress: Default::default(),
            agent: None,
            nodes: vec![
                NodeResult {
                    status: Status::Done,
                    ..Default::default()
                };
                count + 1
            ],
            pending: true,
            error: None,
        },
    ];
    (
        Snapshot {
            id: "test".into(),
            name: "验证".into(),
            context_mode: mode,
            stages,
        },
        messages,
    )
}

#[test]
fn last_of_twenty_three_inputs_gets_fair_share() {
    for mode in [
        ContextMode::Economy,
        ContextMode::Balanced,
        ContextMode::Full,
    ] {
        let (mut flow, mut m) = scenario(23, mode);
        for (i, n) in m[1].nodes.iter_mut().take(23).enumerate() {
            n.text = format!(
                "#BEGIN{i}#{}#END{i}#",
                if i == 3 {
                    "短".into()
                } else {
                    "长".repeat(12000)
                }
            );
        }
        for _ in 0..2 {
            let (p, r) = flow.prompt(23, &m, Access::ReadOnly).unwrap();
            assert_eq!(r.sources.len(), 23);
            assert_eq!(r.shortened.len(), 22);
            for i in 0..23 {
                assert!(p.contains(&format!("#BEGIN{i}#")) && p.contains(&format!("#END{i}#")));
            }
            flow.stages[23].inputs.reverse();
        }
    }
}

#[test]
fn exact_repeats_are_shared_but_distinct_numbers_middle_and_provenance_survive() {
    let (flow, mut m) = scenario(4, ContextMode::Smart);
    let shared = format!(
        "共同约束：{}不可删除-X9{}",
        "甲".repeat(5200),
        "乙".repeat(5500)
    );
    m[1].nodes[0].text = format!("{shared}\n预算 1349");
    m[1].nodes[1].text = format!("{shared}\n预算 1350");
    m[1].nodes[2].text = m[1].nodes[0].text.clone();
    m[1].nodes[3].text = format!("独立：{}唯一值-Z37{}", "前".repeat(6100), "后".repeat(6000));
    let (p, r) = flow.prompt(4, &m, Access::ReadOnly).unwrap();
    assert!(r.shortened.is_empty());
    assert_eq!(p.matches(&shared).count(), 1);
    assert!(r.saved > 21000);
    assert_eq!(r.sources, vec![1, 2, 3, 4]);
    for value in ["1350", "1349", "唯一值-Z37", "同上游 1", "K41", "上游 4"] {
        assert!(p.contains(value));
    }
    assert!(!p.contains("中间省略"));
    eprintln!("packed={} net_saved={}", p.chars().count(), r.saved);
}

#[test]
fn transitive_context_follows_only_approved_paths_and_never_replays_rejected_results() {
    let (mut f, mut m) = scenario(4, ContextMode::Smart);
    for i in [1, 2, 3] {
        f.stages[i].inputs = vec!["s0".into()];
    }
    f.stages[4].inputs = vec!["s1".into(), "s2".into(), "s3".into()];
    m[1].nodes[0].selected = vec!["s1".into(), "s2".into()];
    for (i, t) in ["祖先X", "左Y", "右Z", "禁传"].iter().enumerate() {
        m[1].nodes[i].text = t.to_string();
    }
    m[1].nodes[3].status = Status::Skipped;
    m[1].nodes[1].original = Some("禁传原稿".into());
    assert!(
        !f.prompt(4, &m, Access::ReadOnly)
            .unwrap()
            .0
            .contains("祖先X")
    );
    f.stages[4].include_ancestors = true;
    let (p, r) = f.prompt(4, &m, Access::ReadOnly).unwrap();
    assert_eq!(p.matches("祖先X").count(), 1);
    assert!(!p.contains("禁传"));
    assert_eq!(r.sources, vec![2, 3, 1]);
}

#[test]
fn smart_history_is_opt_in_for_downstream_and_only_successes_survive() {
    let (mut f, mut m) = scenario(1, ContextMode::Smart);
    for i in 0..12 {
        let mut pair = m[m.len() - 2..].to_vec();
        pair[0].text = format!("旧问题#{i}#");
        pair[1].pending = false;
        pair[1].text = format!("旧答复#{i}#");
        if i == 9 {
            pair[1].error = Some("失败".into());
        }
        m.splice(0..0, pair);
    }
    assert!(
        !f.prompt(1, &m, Access::ReadOnly)
            .unwrap()
            .0
            .contains("旧问题")
    );
    f.stages[1].include_history = true;
    let (p, r) = f.prompt(1, &m, Access::ReadOnly).unwrap();
    assert!(p.contains("旧问题#11#") && p.contains("旧答复#0#") && !p.contains("#9#"));
    assert_eq!(r.history, 11);
    f.stages[0].exclude_history = true;
    assert_eq!(f.prompt(0, &m, Access::ReadOnly).unwrap().1.history, 0);
}

#[test]
fn oversized_context_is_not_silently_sent_and_history_with_markers_cannot_forge_references() {
    let (f, mut m) = scenario(2, ContextMode::Smart);
    for (i, n) in m[1].nodes.iter_mut().enumerate() {
        n.text = format!("〔共用1〕{}\n{i}", "a".repeat(65000));
    }
    let (p, mut r) = f.prompt(2, &m, Access::ReadOnly).unwrap();
    assert_eq!(r.saved, 0);
    r.chars = p.chars().count();
    assert!(r.check_limit().is_err());
}

// Deliberately opt-in. Only synthetic shared data, two read-only one-shot
// requests and an empty temporary project. Do not log prompts or credentials.
#[test]
#[ignore = "Two small real Codex requests: baseline and packed, synthetic inputs only"]
fn real_handoff_comparison() {
    let dir = std::env::temp_dir().join(format!("tide-compare-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&dir).unwrap();
    let tools = crate::agents::discover();
    let tool = tools.iter().find(|t| t.id == Agent::Codex).unwrap();
    let cat = Catalog::load(tool, &dir);
    let mut settings = Selection {
        model: cat.current.clone(),
        effort: Some("low".into()),
    };
    if cat.resolve(Agent::Codex, &settings).is_err() {
        settings.effort = None;
    }
    let settings = cat.resolve(Agent::Codex, &settings).unwrap();
    let (mut f, mut m) = scenario(3, ContextMode::Smart);
    let key = uuid::Uuid::new_v4().simple().to_string();
    let expected = format!(
        "{}-{}-{}-{}",
        &key[..4],
        &key[4..8],
        &key[8..12],
        &key[12..16]
    );
    let shared = format!(
        "公共编号={}；材料仅供核验；{}",
        &key[..4],
        "春季展览登记，入场凭证按编号核对。".repeat(14)
    );
    for (i, n) in m[1].nodes[..3].iter_mut().enumerate() {
        n.text = format!("{shared}\n分支码={}", &key[4 + 4 * i..8 + 4 * i]);
    }
    m[0].text="这是纯文本测试。只回复 公共编号-上游1分支码-上游2分支码-上游3分支码，用 ASCII 短横线分隔，不加空格或标点。不要调用工具。".into();
    f.stages[3].role.duty = "按指定顺序原样拼接编号，禁止使用工具。".into();
    let (packed, r) = f.prompt(3, &m, Access::ReadOnly).unwrap();
    let marker = "--- 上游 1 ·";
    let start = packed.find("〔共用N〕").unwrap();
    let end = packed.find(marker).unwrap();
    let baseline = format!(
        "{}{}",
        &packed[..start],
        packed[end..].replace("〔共用1〕", &shared)
    );
    assert_eq!(baseline.chars().count() - packed.chars().count(), r.saved);
    let mut measurements = vec![];
    for text in [baseline, packed] {
        let chars = text.chars().count();
        let child = tool
            .start_chat(&dir, None, &settings, &[], Access::ReadOnly)
            .unwrap();
        let mut answer = String::new();
        let mut tokens = None;
        let mut tools_used = false;
        let result = crate::stream::run(
            child,
            crate::stream::Request {
                access: Access::ReadOnly,
                cwd: dir.clone(),
                settings: settings.clone(),
                session: None,
                text,
                images: vec![],
            },
            |t| {
                answer.clone_from(&t.text);
                tokens = t.reported_tokens;
                tools_used |= t.progress.events.iter().any(|e| e.kind == "tool");
                !tools_used
            },
        );
        assert!(!tools_used, "unexpected tool request");
        assert!(
            result.is_ok(),
            "model call failed: {}",
            result
                .err()
                .unwrap_or_default()
                .chars()
                .take(100)
                .collect::<String>()
        );
        assert!(answer.trim() == expected, "incorrect synthetic ID");
        eprintln!("Verified synthetic join: {chars} prompt chars, {tokens:?} reported tokens");
        measurements.push(tokens);
    }
    if let [Some(a), Some(b)] = measurements[..] {
        eprintln!("Reported total difference: {}", a as i64 - b as i64);
    }
    let _ = fs::remove_dir(dir);
}
