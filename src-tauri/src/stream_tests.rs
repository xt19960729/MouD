use super::*;
use crate::agents::Agent;
use std::{
    fs,
    process::{Command, Stdio},
};
fn request() -> Request {
    Request {
        cwd: std::env::temp_dir(),
        session: None,
        settings: Selection {
            model: Some("gpt-5".into()),
            effort: Some("low".into()),
        },
        text: "local test".into(),
        images: vec![],
    }
}
fn events() -> Vec<Value> {
    vec![
        json!({"id":1,"result":{}}),
        json!({"id":2,"result":{"thread":{"id":"chat"}}}),
        json!({"id":3,"result":{"turn":{"id":"q"}}}),
        json!({"method":"item/agentMessage/delta","params":{"threadId":"chat","turnId":"q","itemId":"msg","delta":"A"}}),
    ]
}
#[test]
fn early_delta_then_authoritative_completion() {
    let (tx, rx) = mpsc::channel();
    for e in events() {
        tx.send(e).unwrap();
    }
    tx.send(json!({"method":"item/completed","params":{"threadId":"chat","turnId":"q","item":{"type":"agentMessage","id":"msg","text":"ABC","phase":"final_answer"}}})).unwrap();
    tx.send(json!({"method":"turn/completed","params":{"threadId":"chat","turn":{"id":"q","status":"completed"}}})).unwrap();
    drop(tx);
    let mut written = vec![];
    let mut seen = vec![];
    exchange(&mut written, rx, request(), |t| {
        seen.push((t.text.clone(), t.complete));
        true
    })
    .unwrap();
    assert!(seen.contains(&("A".into(), false)));
    assert_eq!(seen.last(), Some(&("ABC".into(), true)));
    let msgs = String::from_utf8(written)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(msgs[2]["params"]["sandbox"], "read-only");
    assert_eq!(msgs[3]["params"]["approvalPolicy"], "never");
    assert_eq!(msgs[3]["params"]["effort"], "low");
    assert_eq!(msgs[3]["params"]["sandboxPolicy"]["type"], "readOnly");
    assert_eq!(msgs[3]["params"]["model"], "gpt-5");
}
#[test]
fn streamed_parts_reconcile_late_commentary_and_multiple_answers() {
    let mut s = Stream::default();
    s.message("a", "进度", "", true, false);
    s.message("a", "进度", "commentary", false, true);
    s.message("b", "第一", "", true, false);
    s.message("b", "段", "", true, false);
    s.message("c", "", "final_answer", false, false);
    s.message("c", "第二段", "", true, false);
    assert_eq!(s.turn.text, "第一段\n\n第二段");
    s.message("c", "第二段。", "final_answer", false, true);
    assert_eq!(s.turn.text, "第一段\n\n第二段。");
    assert_eq!(s.turn.progress.events[0].detail, "进度");
}
#[test]
fn claude_multiple_blocks_replace_their_streamed_copy() {
    let mut turn = Turn::default();
    for text in ["甲", "乙"] {
        turn.accept(Agent::Claude, &json!({"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"text","text":text}}}).to_string());
    }
    turn.accept(Agent::Claude, r#"{"type":"assistant","message":{"content":[{"type":"text","text":"甲"},{"type":"text","text":"乙"}]}}"#);
    assert_eq!(turn.text, "甲\n\n乙");
}
#[test]
fn disconnect_preserves_visible_partial_output() {
    let (tx, rx) = mpsc::channel();
    for e in events() {
        tx.send(e).unwrap();
    }
    drop(tx);
    let mut last = String::new();
    assert!(
        exchange(vec![], rx, request(), |t| {
            last = t.text.clone();
            true
        })
        .is_err()
    );
    assert_eq!(last, "A");
}
#[test]
fn progress_filters_and_isolates_events() {
    let mut s = Stream::default();
    s.turn.session = Some("chat".into());
    s.turn_id = "q".into();
    for (thread, turn) in [("another", "q"), ("chat", "old")] {
        assert!(
            !s.event(
                "item/agentMessage/delta",
                &json!({"threadId":thread,"turnId":turn,"itemId":"msg","delta":"private"})
            )
            .unwrap()
        )
    }
    for item in [
        json!({"type":"reasoning","id":"1","summary":["private"]}),
        json!({"type":"agentMessage","id":"2","text":"正在查看文件","phase":"commentary"}),
        json!({"type":"commandExecution","id":"3","command":"private","aggregatedOutput":"private","commandActions":[{"type":"read","name":"main.rs"}],"exitCode":0}),
    ] {
        for method in ["item/started", "item/completed"] {
            s.event(method, &json!({"threadId":"chat","turnId":"q","item":item}))
                .unwrap();
        }
    }
    s.event(
        "turn/plan/updated",
        &json!({"threadId":"chat","turnId":"q","plan":[{"step":"分析","status":"inProgress"}]}),
    )
    .unwrap();
    assert!(s.turn.text.is_empty());
    assert_eq!(s.turn.progress.events.len(), 2);
    assert_eq!(s.turn.progress.plan.len(), 1);
    let out = serde_json::to_string(&s.turn.progress).unwrap();
    assert!(!out.contains("private"));
    assert!(out.contains("main.rs") && out.contains("正在查看文件"));
}
#[test]
fn claude_deltas_and_final_block_are_not_duplicated() {
    let mut turn = Turn::default();
    for data in [
        json!({"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"你"}}}),
        json!({"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"hidden"}}}),
    ] {
        turn.accept(Agent::Claude, &data.to_string());
    }
    assert_eq!(turn.text, "你");
    turn.accept(
        Agent::Claude,
        r#"{"type":"assistant","message":{"content":[{"type":"text","text":"你好"}]}}"#,
    );
    assert_eq!(turn.text, "你好");
}
#[test]
#[ignore = "Needs a local Codex CLI; the provider is an isolated loopback fixture"]
fn local_codex_stream_resume() {
    let tools = agents::discover();
    let tool = tools.iter().find(|t| t.id == Agent::Codex).unwrap();
    let mut server = Command::new("node")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../tests/mock-provider.mjs"
        ))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let port = BufReader::new(server.stdout.take().unwrap())
        .lines()
        .next()
        .unwrap()
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let root = std::env::temp_dir().join(format!("tide-cli-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let home = root.join("home");
    fs::create_dir(&home).unwrap();
    fs::write(
        home.join("config.toml"),
        format!(
            r#"model = "gpt-5"
model_provider = "tide_local"
[model_providers.tide_local]
name = "Tide local fixture"
base_url = "http://127.0.0.1:{port}/v1"
wire_api = "responses"
requires_openai_auth = false
request_max_retries = 0
stream_max_retries = 0
"#
        ),
    )
    .unwrap();
    use crate::attachments::{Batch, Payload, Upload};
    use base64::prelude::*;
    let mut session = None;
    let batch = Batch::create(
        &root,
        vec![
            Upload {
                name: "材料.txt".into(),
                mime: "text/plain".into(),
                data: "tide-test-document-426".into(),
            },
            Upload {
                name: "图标.png".into(),
                mime: "image/png".into(),
                data: BASE64_STANDARD.encode(include_bytes!("../icons/icon.png")),
            },
        ],
    )
    .unwrap();
    let payload = Payload::load(&root, &batch.files, "local test".into()).unwrap();
    for i in 1..=2 {
        let mut cmd = tool.command(&root).unwrap();
        cmd.env("CODEX_HOME", &home)
            .env_remove("OPENAI_API_KEY")
            .env_remove("CODEX_API_KEY")
            .env_remove("OPENAI_BASE_URL")
            .env("NO_PROXY", "localhost,127.0.0.1")
            .stderr(Stdio::null());
        let child = cmd.arg("app-server").spawn().unwrap();
        let mut req = request();
        if i == 1 {
            req.images = payload.images_as_data().unwrap();
            req.text = payload.text.clone();
        }
        req.session = session.clone();
        req.cwd = root.clone();
        let mut seen = vec![];
        run(child, req, |t| {
            if let Some(id) = &t.session {
                if let Some(old) = &session {
                    assert_eq!(old, id)
                }
                session = Some(id.clone())
            }
            seen.push((t.text.clone(), t.complete));
            true
        })
        .unwrap();
        assert!(session.is_some());
        assert!(seen.contains(&("收到".into(), false)), "{seen:?}");
        assert_eq!(seen.last(), Some(&(format!("收到第{i}轮。"), true)));
    }
    let mut cmd = tool
        .with_inputs(&root, None, &request().settings, &payload.images)
        .unwrap();
    cmd.env("CODEX_HOME", &home)
        .env_remove("OPENAI_API_KEY")
        .env_remove("CODEX_API_KEY")
        .env_remove("OPENAI_BASE_URL")
        .env("NO_PROXY", "localhost,127.0.0.1");
    let mut child = cmd.spawn().unwrap();
    writeln!(child.stdin.take().unwrap(), "{}", payload.text).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("收到第3轮。"));
    drop(batch);
    drop(server.stdin.take());
    server.wait().unwrap();
    assert_eq!(root.parent(), Some(std::env::temp_dir().as_path()));
    assert!(
        root.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("tide-cli-")
    );
    fs::remove_dir_all(root).unwrap();
}
