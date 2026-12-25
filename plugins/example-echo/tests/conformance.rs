//! Protocol conformance: the host against the real echo binary.

use std::path::Path;

use consolier_plugin::proto::ExecuteParams;
use consolier_plugin::{PluginHandle, Redactor};
use serde_json::json;

fn echo_bin() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_consolier-plugin-echo"))
}

#[tokio::test]
async fn handshake_describe_and_say() {
    let handle = PluginHandle::spawn("echo", echo_bin(), Redactor::default())
        .await
        .expect("spawn");
    assert_eq!(handle.manifest.name, "echo");
    assert_eq!(
        handle.manifest.connectors[0].ops,
        vec!["say", "stream", "fail"]
    );

    let out = handle
        .execute(
            ExecuteParams {
                connector: None,
                op: "say".into(),
                request: json!({"hi": 1}),
            },
            |_| {},
            None,
        )
        .await
        .expect("say");
    assert_eq!(out["echoed"]["hi"], 1);
    assert_eq!(out["success"], true);
}

#[tokio::test]
async fn streaming_lines_arrive_in_order() {
    let handle = PluginHandle::spawn("echo", echo_bin(), Redactor::default())
        .await
        .expect("spawn");
    let mut lines = Vec::new();
    let out = handle
        .execute(
            ExecuteParams {
                connector: None,
                op: "stream".into(),
                request: json!({"lines": 5}),
            },
            |l| lines.push(l.to_string()),
            None,
        )
        .await
        .expect("stream");
    assert_eq!(out["lines"], 5);
    assert_eq!(lines.len(), 5);
    assert_eq!(lines[0], "line 1 of 5");
    assert_eq!(lines[4], "line 5 of 5");
}

#[tokio::test]
async fn errors_come_back_as_errors() {
    let handle = PluginHandle::spawn("echo", echo_bin(), Redactor::default())
        .await
        .expect("spawn");
    let err = handle
        .execute(
            ExecuteParams {
                connector: None,
                op: "fail".into(),
                request: json!({"message": "boom"}),
            },
            |_| {},
            None,
        )
        .await
        .expect_err("fail op errors");
    assert!(err.to_string().contains("boom"), "{err}");
}

#[tokio::test]
async fn concurrent_requests_are_multiplexed() {
    let handle = std::sync::Arc::new(
        PluginHandle::spawn("echo", echo_bin(), Redactor::default())
            .await
            .expect("spawn"),
    );
    let mut tasks = Vec::new();
    for i in 0..8u64 {
        let h = handle.clone();
        tasks.push(tokio::spawn(async move {
            let out = h
                .execute(
                    ExecuteParams {
                        connector: None,
                        op: "say".into(),
                        request: json!({"i": i}),
                    },
                    |_| {},
                    None,
                )
                .await
                .expect("say");
            assert_eq!(out["echoed"]["i"], i);
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }
}
