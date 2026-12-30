//! `kubernetes` exec and logs against a local stand-in for the API server.
//! For exec it is a WebSocket that sends scripted messages in the
//! remote-command protocol, where the first byte of each message names its
//! channel. For logs it sends one scripted HTTP response.

#![cfg(feature = "kubernetes")]

use std::path::PathBuf;
use std::time::Duration;

use consolier_core::CallCtx;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_util::sync::CancellationToken;

const STDOUT: u8 = 1;
const STDERR: u8 = 2;
const STATUS: u8 = 3;

const SUCCEEDED: &[u8] = br#"{"metadata":{},"status":"Success"}"#;
const EXITED_WITH_3: &[u8] = br#"{"metadata":{},"status":"Failure","reason":"NonZeroExitCode","message":"command terminated with non-zero exit code: exit status 3","details":{"causes":[{"reason":"ExitCode","message":"3"}]}}"#;

/// Accept one exec request, send the messages, then drop the connection.
async fn serve_exec(listener: TcpListener, messages: Vec<(u8, Vec<u8>)>) {
    let (stream, _) = listener.accept().await.unwrap();
    // The callback's error type is fixed by tungstenite.
    #[allow(clippy::result_large_err)]
    let accept = |request: &Request, mut response: Response| {
        assert_eq!(
            request.uri().path(),
            "/api/v1/namespaces/default/pods/web/exec"
        );
        let protocol = "v5.channel.k8s.io".parse().unwrap();
        response
            .headers_mut()
            .insert("Sec-WebSocket-Protocol", protocol);
        Ok(response)
    };
    let mut socket = tokio_tungstenite::accept_hdr_async(stream, accept)
        .await
        .unwrap();
    for (channel, data) in messages {
        let message = [&[channel], data.as_slice()].concat();
        socket.send(Message::binary(message)).await.unwrap();
    }
    // Once the status is out the client hangs up; wait for that, so nothing
    // already sent is lost. Without a status there is nothing to wait for.
    let _ = tokio::time::timeout(Duration::from_millis(200), socket.next()).await;
}

/// Accept one logs request and answer it, then drop the connection.
async fn serve_logs(listener: TcpListener, status: &str, length: usize, body: &[u8]) {
    let (stream, _) = listener.accept().await.unwrap();
    let mut stream = BufReader::new(stream);
    let mut request = String::new();
    while !request.ends_with("\r\n\r\n") {
        stream.read_line(&mut request).await.unwrap();
    }
    assert!(request.starts_with("GET /api/v1/namespaces/default/pods/web/log?"));
    let head = format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\n\r\n");
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(body).await.unwrap();
    stream.flush().await.unwrap();
}

struct Kubeconfig(PathBuf);

impl Kubeconfig {
    fn new(name: &str, port: u16) -> Kubeconfig {
        let path = std::env::temp_dir().join(format!(
            "consolier-kubeconfig-test-{}-{name}",
            std::process::id()
        ));
        let config = json!({
            "apiVersion": "v1",
            "kind": "Config",
            "current-context": "test",
            "contexts": [{"name": "test", "context": {"cluster": "test", "user": "test"}}],
            "clusters": [{"name": "test", "cluster": {"server": format!("http://127.0.0.1:{port}")}}],
            "users": [{"name": "test", "user": {}}],
        });
        std::fs::write(&path, config.to_string()).unwrap();
        Kubeconfig(path)
    }
}

impl Drop for Kubeconfig {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The connector's result when the pod's command produces these messages.
async fn exec(name: &str, messages: Vec<(u8, Vec<u8>)>) -> Value {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(serve_exec(listener, messages));
    call(name, port, json!({"op": "exec", "cmd": ["run"]})).await
}

/// The connector's result for a logs request answered with this status, this
/// `Content-Length` and this body.
async fn logs(name: &str, status: &'static str, length: usize, body: &'static [u8]) -> Value {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(serve_logs(listener, status, length, body));
    call(name, port, json!({"op": "logs"})).await
}

/// Make this call for the pod `web`, with the API server on `port`.
async fn call(name: &str, port: u16, mut payload: Value) -> Value {
    let kubeconfig = Kubeconfig::new(name, port);

    let mut connections = indexmap::IndexMap::new();
    connections.insert(
        "cluster".to_string(),
        consolier_spec::Connection::Kubernetes {
            context: None,
            namespace: None,
            kubeconfig: Some(kubeconfig.0.display().to_string()),
        },
    );
    let ctx = CallCtx {
        cancel: CancellationToken::new(),
        timeout: None,
        emit: None,
        connections,
        redact: Default::default(),
    };
    let registry = consolier_connectors::builtin_registry();
    payload["conn"] = json!("cluster");
    payload["name"] = json!("web");
    let connector = registry.get("kubernetes").unwrap();
    tokio::time::timeout(Duration::from_secs(10), connector.execute(payload, &ctx))
        .await
        .expect("the kubernetes call hung")
        .unwrap()
}

#[tokio::test]
async fn successful_command_returns_its_output_unchanged() {
    let messages = vec![
        (STDOUT, b"no newline at the end".to_vec()),
        (STATUS, SUCCEEDED.to_vec()),
    ];
    let out = exec("ok", messages).await;
    assert_eq!(
        (&out["success"], &out["stdout"]),
        (&json!(true), &json!("no newline at the end"))
    );
}

#[tokio::test]
async fn invalid_utf8_in_stdout_is_replaced() {
    let messages = vec![
        (STDOUT, b"one\nb\xffd\nthree\n".to_vec()),
        (STATUS, SUCCEEDED.to_vec()),
    ];
    let out = exec("stdout", messages).await;
    assert_eq!(out["stdout"], "one\nb\u{fffd}d\nthree\n");
}

#[tokio::test]
async fn invalid_utf8_in_stderr_is_replaced() {
    let messages = vec![(STDERR, b"b\xffd\n".to_vec()), (STATUS, SUCCEEDED.to_vec())];
    let out = exec("stderr", messages).await;
    assert_eq!(out["stderr"], "b\u{fffd}d\n");
}

#[tokio::test]
async fn character_split_across_messages_stays_intact() {
    // U+00E9 is the two bytes C3 A9.
    let messages = vec![
        (STDOUT, b"caf\xc3".to_vec()),
        (STDOUT, b"\xa9".to_vec()),
        (STATUS, SUCCEEDED.to_vec()),
    ];
    let out = exec("split", messages).await;
    assert_eq!(out["stdout"], "caf\u{e9}");
}

#[tokio::test]
async fn large_stderr_before_stdout_does_not_hang() {
    // The client library buffers 1 KiB per stream.
    let messages = vec![
        (STDERR, vec![b'e'; 65_536]),
        (STDOUT, b"done".to_vec()),
        (STATUS, SUCCEEDED.to_vec()),
    ];
    let out = exec("large", messages).await;
    assert_eq!(
        (out["stderr"].as_str().unwrap().len(), &out["stdout"]),
        (65_536, &json!("done"))
    );
}

#[tokio::test]
async fn failed_command_reports_why() {
    let messages = vec![(STATUS, EXITED_WITH_3.to_vec())];
    let out = exec("failed", messages).await;
    assert_eq!(
        (&out["success"], &out["error"]),
        (
            &json!(false),
            &json!("command terminated with non-zero exit code: exit status 3")
        )
    );
}

#[tokio::test]
async fn connection_lost_before_the_status_is_a_failure() {
    let out = exec("lost", vec![(STDOUT, b"partial".to_vec())]).await;
    assert_eq!(
        (&out["success"], &out["stdout"]),
        (&json!(false), &json!("partial"))
    );
}

#[tokio::test]
async fn logs_are_returned_unchanged() {
    let out = logs("logs-ok", "200 OK", 8, b"one\ntwo\n").await;
    assert_eq!(out, json!({"success": true, "stdout": "one\ntwo\n"}));
}

#[tokio::test]
async fn invalid_utf8_in_logs_is_replaced() {
    let out = logs("logs-bytes", "200 OK", 14, b"one\nb\xffd\nthree\n").await;
    assert_eq!(
        out,
        json!({"success": true, "stdout": "one\nb\u{fffd}d\nthree\n"})
    );
}

#[tokio::test]
async fn server_error_with_invalid_utf8_is_still_a_failure() {
    let out = logs("logs-error", "502 Bad Gateway", 5, b"bad\xff\n").await;
    assert_eq!(out["success"], false);
}

#[tokio::test]
async fn logs_cut_short_are_a_failure() {
    let out = logs("logs-cut", "200 OK", 100, b"partial").await;
    assert_eq!(out["success"], false);
}

#[tokio::test]
async fn unreachable_cluster_is_a_clear_failure() {
    // Free the port again, so that nothing listens on it.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);

    let result = call("unreachable", port, json!({"op": "list", "kind": "Pod"})).await;
    assert_eq!(result["success"], false, "{result}");
    let error = result["error"].as_str().unwrap();
    assert!(error.contains("refused"), "{error}");
}

#[tokio::test]
async fn refusal_by_the_server_is_shown_in_its_own_words() {
    let body = br#"{"kind":"Status","status":"Failure","message":"pods \"web\" not found","reason":"NotFound","code":404}"#;
    let result = logs("refusal", "404 Not Found", body.len(), body).await;
    assert_eq!(result["error"], r#"pods "web" not found"#);
}
