use super::*;
use crate::agents::{self, Agent};
use std::{
    fs,
    process::{Command, Stdio},
};

fn desktop() -> Tool {
    agents::discover()
        .into_iter()
        .find(|t| t.id == Agent::Dsh && t.path.is_some())
        .unwrap()
}

#[test]
fn preview_is_scoped_by_session_attempt_and_reconciled_with_acp() {
    let frame = |session, attempt, kind, text| {
        json!({
            "method":"_tide/stream","params":{"sessionId":session,"attempt":attempt,"kind":kind,"text":text}
        })
    };
    let committed = |text| {
        json!({"method":"session/update","params":{
            "sessionId":"chat","update":{"sessionUpdate":"agent_message_chunk","content":{"text":text}}
        }})
    };
    let messages = [
        frame("chat", "a", "start", ""),
        frame("chat", "a", "thinking", "private"),
        frame("chat", "a", "text", "草稿"),
        frame("chat", "a", "discard", ""),
        frame("chat", "b", "start", ""),
        frame("other", "b", "text", "wrong"),
        frame("chat", "a", "text", "late"),
        frame("chat", "b", "text", "第一"),
        frame("chat", "b", "text", "段"),
        committed("第一"),
        committed("段"),
        frame("chat", "c", "start", ""),
        frame("chat", "c", "text", "第二段。"),
        committed("第二段"),
        json!({"id":5,"result":{"stopReason":"end_turn"}}),
    ];
    let input = messages
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let mut turn = Turn::default();
    turn.session = Some("chat".into());
    let mut seen = Vec::new();
    rpc(
        &mut Vec::new(),
        &mut input.as_bytes(),
        5,
        "session/prompt",
        json!({}),
        &mut turn,
        &mut |t| {
            seen.push(t.text.clone());
            true
        },
    )
    .unwrap();
    seen.dedup();
    assert_eq!(
        seen,
        [
            "",
            "草稿",
            "",
            "第一",
            "第一段",
            "第一段第二段。",
            "第一段第二段"
        ]
    );
    assert_eq!(turn.text, "第一段第二段");
}

#[test]
fn errors_are_sanitized() {
    assert!(
        diagnostic("Error: EPERM: operation not permitted, open private-path")
            .unwrap()
            .contains("Windows")
    );
    assert!(diagnostic("Node.js v24.22.3").is_none());
    assert!(diagnostic("provider token: secret").is_none());
    assert!(
        diagnostic("pi-ai provider \"workbuddy\" has no configured model \"x\"")
            .unwrap()
            .contains("WorkBuddy")
    );
}

#[test]
fn acp_requires_confirmation_and_forwards_chunks_before_completion() {
    let route = "fixture/test";
    assert!(!confirmed_model(&Value::Null, route));
    assert!(!confirmed_model(
        &json!([{"id":"model","currentValue":["other","test"]}]),
        route
    ));
    assert!(confirmed_model(
        &json!([{"id":"model","currentValue":["fixture","test"]}]),
        route
    ));
    let mut pipe = std::io::Cursor::new(concat!(
        r#"{"id":5,"method":"session/request_permission","params":{"options":[]}}"#,
        "\n",
        r#"{"method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"text":"回"}}}}"#,
        "\n",
        r#"{"method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"text":"复"}}}}"#,
        "\n",
        r#"{"id":5,"result":{"stopReason":"end_turn"}}"#,
        "\n"
    ));
    let mut seen = Vec::new();
    let mut writer = Vec::new();
    let result = rpc(
        &mut writer,
        &mut pipe,
        5,
        "session/prompt",
        json!({}),
        &mut Turn::default(),
        &mut |turn| {
            seen.push(turn.text.clone());
            true
        },
    )
    .unwrap();
    assert_eq!(seen, ["回", "回复"]);
    assert_eq!(result["stopReason"], "end_turn");
    assert!(String::from_utf8(writer).unwrap().contains("cancelled"));
}

#[test]
fn profile_contains_only_model_settings() {
    let entries = profile_entries(
        &[
            json!({"id":"dsh-connect-workbuddy","config":{"regions":{"cn":{
            "enabled":true,"enabledModelIds":["a"],"pool":{"memberAccountIds":["secret"]},
            "lastCatalog":[{"id":"a","token":"secret"}]}},"cliBridge":{"enabled":true}}}),
            json!({"id":"llm-pi-ai","config":{"providers":{"test":{"baseURL":"https://example.org/v1",
            "apiKey":"secret","apiKeyEnv":"TEST_API_KEY","models":[{"id":"one"},{"id":"secret","hidden":true}]},
            "bad":{"baseURL":"https://example.org/?key=secret"}}}}),
            json!({"id":"secret","name":"secret"}),
        ],
        true,
    );
    let data = serde_json::to_string(&entries).unwrap();
    assert!(!data.contains("secret") && !data.contains("cliBridge"));
    assert!(data.contains("TEST_API_KEY") && data.contains("dsh-connect-workbuddy/acp"));
}

// This test never issues session/prompt. Check the actual ACP model switch,
// then re-open an empty session in a second instance of the installed runtime.
#[test]
#[ignore = "Needs a local DSH Desktop with WorkBuddy; metadata only"]
fn local_workbuddy_metadata() {
    let tool = desktop();
    assert!(tool.startup_notice.is_none(), "{:?}", tool.startup_notice);
    let cwd = std::env::current_dir().unwrap();
    let mut session = None;
    for _ in 0..2 {
        let mut child = tool
            .with_inputs(&cwd, None, &Selection::default(), &[], Access::ReadOnly)
            .unwrap()
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut writer = child.stdin.take().unwrap();
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        let mut turn = Turn::default();
        let mut ignore = |_: &Turn| true;
        initialize(&mut writer, &mut reader, &mut turn, &mut ignore).unwrap();
        let (method, params) = if session.is_some() {
            (
                "session/resume",
                json!({"sessionId":session,"cwd":cwd,"mcpServers":[]}),
            )
        } else {
            ("session/new", json!({"cwd":cwd,"mcpServers":[]}))
        };
        let opened = rpc(
            &mut writer,
            &mut reader,
            2,
            method,
            params,
            &mut turn,
            &mut ignore,
        )
        .unwrap();
        if session.is_none() {
            session = Some(opened["sessionId"].as_str().unwrap().to_owned());
        }
        let selected = json!(["workbuddy", "minimax-m3.1-flash"]);
        let changed = rpc(
            &mut writer,
            &mut reader,
            3,
            "session/set_config_option",
            json!({
                "sessionId":session,"configId":"model","value":selected.to_string()
            }),
            &mut turn,
            &mut ignore,
        )
        .unwrap();
        let config = changed["configOptions"].as_array().unwrap();
        assert!(confirmed_model(
            &changed["configOptions"],
            "workbuddy/minimax-m3.1-flash"
        ));
        let effort = config.iter().find(|v| v["id"] == "reasoning_effort");
        eprintln!("efforts: {:?}", effort.map(|v| &v["options"]));
        eprintln!("{method} and WorkBuddy model selection OK");
        rpc(
            &mut writer,
            &mut reader,
            4,
            "session/close",
            json!({"sessionId":session}),
            &mut turn,
            &mut ignore,
        )
        .unwrap();
        drop(writer);
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[test]
#[ignore = "Installed DSH CLI or Desktop with a temporary loopback-only provider"]
fn local_dsh_stream_resume() {
    let mut tool = desktop();
    let mut server = Command::new("node")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../tests/mock-dsh-provider.mjs"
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
    let root = std::env::temp_dir().join(format!("tide-dsh-{}", uuid::Uuid::new_v4()));
    let home = root.join("dsh");
    fs::create_dir_all(&root).unwrap();
    let fixture_keys = "version: 1\nrefs:\n  TIDE_FIXTURE_API_KEY: tide-fixture\n";
    fs::write(root.join(".credentials.yaml"), fixture_keys).unwrap();
    let entries = profile_entries(
        &[
            json!({"id":"llm-pi-ai","config":{"providers":{"fixture":{
                "displayName":"Loopback","api":"openai-completions","apiKeyEnv":"TIDE_FIXTURE_API_KEY",
                "baseURL":format!("http://127.0.0.1:{port}/v1"),
                "models":[{"id":"tide-test","name":"test","input":["text"]}]
            }}}}),
            json!({"id":"agent-default-model","config":{"provider":"fixture","model":"tide-test"}}),
        ],
        false,
    );
    let model = "fixture/tide-test".to_string();
    agents::prepare_dsh_acp_profile(
        &root,
        &home,
        json!({}),
        &entries,
        std::slice::from_ref(&model),
        false,
    )
    .unwrap();
    tool.dsh_runtime_home = Some(home.clone());
    tool.dsh_profile = Some("tide-acp".into());
    tool.startup_notice = None;
    tool.dsh_catalog = None;
    let selection = Selection {
        model: Some(model),
        effort: None,
    };
    let mut session = None;
    let project = root.join("project");
    fs::create_dir(&project).unwrap();
    for (i, input) in ["fixture-first", "fixture-second", "fixture-third"]
        .into_iter()
        .enumerate()
    {
        agents::fixture_mode(&mut tool, i);
        let access = if i == 1 {
            Access::WorkspaceWrite
        } else {
            Access::ReadOnly
        };
        let mut cmd = tool
            .with_inputs(&project, None, &selection, &[], access)
            .unwrap();
        cmd.env_remove("TIDE_FIXTURE_API_KEY")
            .env("NO_PROXY", "localhost,127.0.0.1")
            .env_remove("DEEPSEEK_API_KEY")
            .env_remove("OPENAI_API_KEY")
            .env_remove("CODEX_API_KEY");
        let mut seen = vec![];
        let mut released = false;
        let result = run(
            cmd.spawn().unwrap(),
            &project,
            access,
            session.as_deref(),
            &selection,
            input,
            &[],
            |turn| {
                if !released && turn.text == "回复" && !turn.complete {
                    server.stdin.as_mut().unwrap().write_all(b"go\n").unwrap();
                    released = true;
                }
                seen.push((turn.text.clone(), turn.complete));
                true
            },
        )
        .unwrap();
        if i > 0 {
            assert_eq!(result.session, session);
        }
        assert!(result.complete && result.session.is_some());
        assert_eq!(result.reported_tokens, Some(30));
        assert_eq!(result.text, format!("回复{}", i + 1));
        assert!(
            seen.contains(&("回复".into(), false)),
            "missing live prefix: {seen:?}"
        );
        assert!(seen.contains(&(result.text.clone(), false)), "{seen:?}");
        let output = project.join(format!("result-{i}.txt"));
        if i == 1 {
            assert_eq!(fs::read_to_string(output).unwrap(), "tide-fixture-file");
        } else {
            assert!(!output.exists());
        }
        assert!(!root.join("outside.txt").exists());
        session = result.session;
    }
    drop(server.stdin.take());
    server.wait().unwrap();
    assert_eq!(
        fs::read_to_string(root.join(".credentials.yaml")).unwrap(),
        fixture_keys
    );
    assert!(!home.join(".credentials.yaml").exists());
    assert!(
        !fs::read_to_string(home.join("profiles/tide-acp/cordis.patch.yml"))
            .unwrap()
            .contains("tide-fixture")
    );
    assert_eq!(root.parent(), Some(std::env::temp_dir().as_path()));
    fs::remove_dir_all(root).unwrap();
}
