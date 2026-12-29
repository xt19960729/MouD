use super::*;
use crate::agents::Agent;
use std::{
    fs,
    process::{Command, Stdio},
};
fn request() -> Request {
    Request {
        access: Access::ReadOnly,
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
fn workspace_sandbox_is_explicit_on_start_resume_and_revocation() {
    let mut req = request();
    req.access = Access::WorkspaceWrite;
    for session in [None, Some("chat".to_owned())] {
        req.session = session;
        assert_eq!(req.thread_request()["params"]["sandbox"], "workspace-write");
        let params = &req.start("chat")["params"];
        assert_eq!(params["cwd"], json!(req.cwd));
        assert_eq!(params["approvalPolicy"], "never");
        assert_eq!(
            params["sandboxPolicy"],
            json!({
                "type":"workspaceWrite","writableRoots":[req.cwd],"networkAccess":false,
                "excludeTmpdirEnvVar":true,"excludeSlashTmp":true
            })
        );
    }
    req.access = Access::ReadOnly;
    assert_eq!(req.thread_request()["method"], "thread/resume");
    assert_eq!(req.thread_request()["params"]["sandbox"], "read-only");
    assert_eq!(
        req.start("chat")["params"]["sandboxPolicy"],
        json!({"type":"readOnly","networkAccess":false})
    );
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
    let mut tool = tools.into_iter().find(|t| t.id == Agent::Codex).unwrap();
    let external = std::env::var_os("TIDE_TEST_WORKSPACE").map(PathBuf::from);
    if let Some(project) = &external {
        crate::store::check_write(project).unwrap();
        assert!(
            !crate::storage::low_integrity().unwrap(),
            "This integration test requires the normal installation context"
        );
    }
    if crate::storage::low_integrity().unwrap() {
        let rejected = tool.start_chat(
            &std::env::temp_dir(),
            None,
            &request().settings,
            &[],
            Access::WorkspaceWrite,
        );
        assert!(rejected.unwrap_err().contains("低完整性"));
        eprintln!(
            "Restricted host: testing read-only streaming. Run the write check from a normal installation."
        );
    }
    let stem = format!("tide-check-{}", uuid::Uuid::new_v4());
    let mut server = Command::new("node")
        .env("TIDE_TEST_NAME", &stem)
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
experimental_bearer_token = "tide-local-fixture-token"
request_max_retries = 0
stream_max_retries = 0
"#
        ),
    )
    .unwrap();
    let isolated = root.join("isolated-home");
    tool.codex_runtime = Some(crate::codex_runtime::Isolated {
        source: home.clone(),
        home: isolated.clone(),
    });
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
    let project = external.unwrap_or_else(|| {
        let dir = root.join("project");
        fs::create_dir(&dir).unwrap();
        dir
    });
    for i in 1..=2 {
        agents::fixture_mode(&mut tool, i - 1);
        let output = project.join(format!("{stem}-{i}.txt"));
        assert!(!output.try_exists().unwrap());
        let cmd = tool.command(&project).unwrap();
        assert!(
            !cmd.get_args()
                .any(|arg| arg.to_string_lossy().contains("tide-local-fixture-token"))
        );
        let mut req = request();
        if i == 1 {
            req.images = payload.images_as_data().unwrap();
            req.text = payload.text.clone();
        }
        req.settings.model = Some("gpt-5.5".into());
        req.access = if i == 1 && !crate::storage::low_integrity().unwrap() {
            Access::WorkspaceWrite
        } else {
            Access::ReadOnly
        };
        let writable = req.access == Access::WorkspaceWrite;
        req.session = session.clone();
        req.cwd = project.clone();
        let child = tool
            .start_chat(
                &project,
                req.session.as_deref(),
                &req.settings,
                &payload.images,
                req.access,
            )
            .unwrap();
        let mut seen = vec![];
        let mut write_done = false;
        let mut reported = None;
        run(child, req, |t| {
            reported = t.reported_tokens;
            for e in &t.progress.events {
                if e.title == "写入文件" {
                    write_done |= e.state == "done";
                }
            }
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
        assert!(reported.is_some_and(|n| n >= 15), "{reported:?}");
        assert!(seen.contains(&("收到".into(), false)), "{seen:?}");
        assert_eq!(seen.last(), Some(&(format!("收到第{i}轮。"), true)));
        if writable {
            assert_eq!(
                fs::read_to_string(&output).unwrap().trim(),
                "tide-fixture-file"
            );
            fs::remove_file(&output).unwrap();
            assert!(!output.try_exists().unwrap());
            assert!(write_done);
            eprintln!("Codex workspace write, read-back and removal verified.");
        } else {
            assert!(!write_done);
            assert!(!output.try_exists().unwrap());
        }
    }
    let child = tool
        .start_chat(
            &root,
            None,
            &request().settings,
            &payload.images,
            Access::ReadOnly,
        )
        .unwrap();
    let mut req = request();
    req.cwd = root.clone();
    req.images = payload.images_as_data().unwrap();
    req.text = payload.text.clone();
    let mut seen = vec![];
    run(child, req, |turn| {
        seen.push((turn.text.clone(), turn.complete));
        true
    })
    .unwrap();
    assert!(seen.contains(&("收到".into(), false)));
    assert_eq!(seen.last(), Some(&("收到第3轮。".into(), true)));
    // Workspace-write can make the CLI persist project trust metadata.
    // It must not copy the provider configuration, credential or user state.
    if let Ok(config) = fs::read_to_string(isolated.join("config.toml")) {
        let config: toml::Table = toml::from_str(&config).unwrap();
        assert!(config.keys().all(|key| key == "projects"));
    }
    assert!(!isolated.join("auth.json").exists());
    assert_eq!(fs::read_dir(home).unwrap().count(), 1);
    fn verify_no_test_key(dir: &std::path::Path) {
        for item in fs::read_dir(dir).unwrap() {
            let item = item.unwrap();
            let ty = item.file_type().unwrap();
            if ty.is_dir() {
                verify_no_test_key(&item.path());
            } else if ty.is_file() {
                let marker = b"tide-local-fixture-token";
                let bytes = fs::read(item.path()).unwrap();
                assert!(
                    !bytes.windows(marker.len()).any(|window| window == marker),
                    "test key persisted in {:?}",
                    item.path()
                );
            }
        }
    }
    verify_no_test_key(&isolated);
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

#[test]
fn usage_counts_only_current_turn_even_with_duplicate_totals() {
    for resumed in [true, false] {
        let mut s = Stream {
            resumed,
            ..Default::default()
        };
        s.turn.session = Some("chat".into());
        for total in [110, 110, 120] {
            s.event("thread/tokenUsage/updated",&json!({"threadId":"chat","tokenUsage":{"last":{"totalTokens":10},"total":{"totalTokens":total}}})).unwrap();
        }
        assert_eq!(s.turn.progress.usage, Some(if resumed { 20 } else { 120 }));
        assert_eq!(s.turn.progress.tokens, Some(10));
    }
}
