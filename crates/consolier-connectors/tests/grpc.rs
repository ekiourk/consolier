//! The grpc connector against a real in-process tonic server: the health
//! service (descriptor-less path) and the same method through the DYNAMIC
//! path with a descriptor pool compiled in-test by protox (no protoc needed).

#![cfg(feature = "grpc")]

use consolier_core::CallCtx;
use serde_json::json;
use tokio_util::sync::CancellationToken;

async fn start_health_server() -> String {
    let (reporter, service) = tonic_health::server::health_reporter();
    reporter
        .set_service_status("demo.Svc", tonic_health::ServingStatus::Serving)
        .await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        tonic::transport::Server::builder()
            .add_service(service)
            .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener))
            .await
            .ok();
    });
    format!("{addr}")
}

fn ctx(endpoint: &str, descriptor_set: Option<&str>) -> CallCtx {
    let mut connections = indexmap::IndexMap::new();
    connections.insert(
        "svc".to_string(),
        consolier_spec::Connection::Grpc {
            endpoint: endpoint.to_string(),
            tls: false,
            descriptor_set: descriptor_set.map(String::from),
        },
    );
    CallCtx {
        cancel: CancellationToken::new(),
        timeout: None,
        emit: None,
        connections,
        redact: Default::default(),
    }
}

async fn check(endpoint: &str, descriptor_set: Option<&str>, service: &str) -> serde_json::Value {
    consolier_connectors::builtin_registry()
        .get("grpc")
        .unwrap()
        .execute(
            json!({"conn": "svc", "method": "grpc.health.v1.Health/Check",
                   "message": {"service": service}}),
            &ctx(endpoint, descriptor_set),
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn health_check_without_descriptors() {
    let addr = start_health_server().await;
    let out = check(&addr, None, "demo.Svc").await;
    assert_eq!(out["success"], true, "{out}");
    assert_eq!(out["status"], "SERVING");

    let out = check(&addr, None, "nope").await;
    assert_eq!(out["success"], false, "{out}");
}

#[tokio::test]
async fn dynamic_call_via_descriptor_set() {
    let proto = r#"
        syntax = "proto3";
        package grpc.health.v1;
        message HealthCheckRequest { string service = 1; }
        message HealthCheckResponse {
          enum ServingStatus { UNKNOWN = 0; SERVING = 1; NOT_SERVING = 2; SERVICE_UNKNOWN = 3; }
          ServingStatus status = 1;
        }
        service Health {
          rpc Check(HealthCheckRequest) returns (HealthCheckResponse);
        }
    "#;
    let dir = std::env::temp_dir().join(format!("consolier-grpc-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("health.proto"), proto).unwrap();
    let fds = protox::compile([dir.join("health.proto")], [&dir]).unwrap();
    let descriptor_path = dir.join("health.pb");
    std::fs::write(&descriptor_path, prost::Message::encode_to_vec(&fds)).unwrap();
    let descriptor_path = descriptor_path.display().to_string();

    let addr = start_health_server().await;

    // Same method, but now resolved and encoded through the descriptor pool
    // and the dynamic codec.
    let out = check(&addr, Some(&descriptor_path), "demo.Svc").await;
    assert_eq!(out["success"], true, "{out}");
    assert_eq!(out["response"]["status"], "SERVING", "{out}");

    // A method missing from the pool reports what is available.
    let out = consolier_connectors::builtin_registry()
        .get("grpc")
        .unwrap()
        .execute(
            json!({"conn": "svc", "method": "grpc.health.v1.Health/Nope", "message": {}}),
            &ctx(&addr, Some(&descriptor_path)),
        )
        .await
        .unwrap();
    assert_eq!(out["success"], false);
    assert!(out["error"].as_str().unwrap().contains("Nope"), "{out}");

    std::fs::remove_dir_all(&dir).ok();
}
