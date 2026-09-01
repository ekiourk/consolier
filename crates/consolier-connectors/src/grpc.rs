//! Dynamic gRPC without generated code: unary calls resolved through a
//! descriptor set shipped with the deck (`consolier` never needs the internet
//! or protoc — the grpcurl model, air-gap first). `grpc.health.v1.Health/Check`
//! works with no descriptor at all.

use async_trait::async_trait;
use consolier_core::{CallCtx, Connector, ConnectorError};
use consolier_spec::{Connection, GrpcCall};
use prost_reflect::{DescriptorPool, DynamicMessage, MethodDescriptor};
use serde_json::{Value, json};

pub struct GrpcConnector;

#[async_trait]
impl Connector for GrpcConnector {
    fn kind(&self) -> &'static str {
        "grpc"
    }

    async fn execute(&self, payload: Value, ctx: &CallCtx) -> Result<Value, ConnectorError> {
        let call: GrpcCall =
            serde_json::from_value(payload).map_err(|e| ConnectorError::Failed(e.to_string()))?;
        let (endpoint, tls, descriptor_set) = match ctx.connections.get(&call.conn) {
            Some(Connection::Grpc {
                endpoint,
                tls,
                descriptor_set,
            }) => (endpoint.clone(), *tls, descriptor_set.clone()),
            Some(_) => {
                return Err(ConnectorError::Failed(format!(
                    "connection {:?} is not grpc",
                    call.conn
                )));
            }
            None => {
                return Err(ConnectorError::Failed(format!(
                    "unknown connection {:?}",
                    call.conn
                )));
            }
        };

        let url = if endpoint.contains("://") {
            endpoint
        } else if tls {
            format!("https://{endpoint}")
        } else {
            format!("http://{endpoint}")
        };

        let work = run(&url, &call, descriptor_set.as_deref());
        let result = tokio::select! {
            r = work => r,
            _ = ctx.cancel.cancelled() => return Err(ConnectorError::Cancelled),
        };
        Ok(result.unwrap_or_else(|e| json!({"success": false, "error": e})))
    }
}

async fn connect(url: &str) -> Result<tonic::transport::Channel, String> {
    let mut endpoint =
        tonic::transport::Endpoint::from_shared(url.to_string()).map_err(|e| e.to_string())?;
    if url.starts_with("https://") {
        endpoint = endpoint
            .tls_config(tonic::transport::ClientTlsConfig::new().with_enabled_roots())
            .map_err(|e| e.to_string())?;
    }
    endpoint
        .connect()
        .await
        .map_err(|e| format!("connect {url}: {e}"))
}

async fn run(url: &str, call: &GrpcCall, descriptor_set: Option<&str>) -> Result<Value, String> {
    // "pkg.Service/Method" (grpcurl style) or "pkg.Service.Method".
    let (service, method) = call
        .method
        .rsplit_once('/')
        .or_else(|| call.method.rsplit_once('.'))
        .ok_or_else(|| format!("method {:?} is not Service/Method", call.method))?;

    // Health works descriptor-less; with a descriptor set it flows through
    // the dynamic path like any other method.
    if service == "grpc.health.v1.Health" && method == "Check" && descriptor_set.is_none() {
        return health(url, call).await;
    }

    let path = descriptor_set.ok_or_else(|| {
        format!(
            "calling {} needs a `descriptor_set` on the connection \
             (build one with `protoc --descriptor_set_out --include_imports`)",
            call.method
        )
    })?;
    let bytes = std::fs::read(path).map_err(|e| format!("descriptor_set {path}: {e}"))?;
    let pool = DescriptorPool::decode(bytes.as_slice())
        .map_err(|e| format!("descriptor_set {path}: {e}"))?;
    let service_desc = pool
        .get_service_by_name(service)
        .ok_or_else(|| format!("service {service:?} not in {path}"))?;
    let method_desc = service_desc
        .methods()
        .find(|m| m.name() == method)
        .ok_or_else(|| format!("method {method:?} not on {service}"))?;
    if method_desc.is_client_streaming() || method_desc.is_server_streaming() {
        return Err("only unary methods are supported (streaming later)".into());
    }

    let message_json = call.message.to_string();
    let mut de = serde_json::Deserializer::from_str(&message_json);
    let request = DynamicMessage::deserialize(method_desc.input(), &mut de).map_err(|e| {
        format!(
            "request does not match {}: {e}",
            method_desc.input().full_name()
        )
    })?;

    let channel = connect(url).await?;
    let mut client = tonic::client::Grpc::new(channel);
    client.ready().await.map_err(|e| e.to_string())?;
    let path = http::uri::PathAndQuery::try_from(format!("/{service}/{method}"))
        .map_err(|e| e.to_string())?;
    let response = client
        .unary(
            tonic::Request::new(request),
            path,
            DynamicCodec(method_desc.clone()),
        )
        .await
        .map_err(|status| format!("{}: {}", status.code(), status.message()))?
        .into_inner();

    let body = serde_json::to_value(&response).map_err(|e| e.to_string())?;
    Ok(json!({"success": true, "response": body}))
}

async fn health(url: &str, call: &GrpcCall) -> Result<Value, String> {
    use tonic_health::pb::health_client::HealthClient;
    let channel = connect(url).await?;
    let service = call.message["service"].as_str().unwrap_or("").to_string();
    let response = HealthClient::new(channel)
        .check(tonic_health::pb::HealthCheckRequest { service })
        .await
        .map_err(|status| format!("{}: {}", status.code(), status.message()))?
        .into_inner();
    let status = response.status().as_str_name();
    Ok(json!({"success": status == "SERVING", "status": status}))
}

/// Encode/decode `DynamicMessage` for one method — no generated code.
#[derive(Clone)]
struct DynamicCodec(MethodDescriptor);

impl tonic::codec::Codec for DynamicCodec {
    type Encode = DynamicMessage;
    type Decode = DynamicMessage;
    type Encoder = DynamicEncoder;
    type Decoder = DynamicDecoder;

    fn encoder(&mut self) -> Self::Encoder {
        DynamicEncoder
    }
    fn decoder(&mut self) -> Self::Decoder {
        DynamicDecoder(self.0.clone())
    }
}

struct DynamicEncoder;

impl tonic::codec::Encoder for DynamicEncoder {
    type Item = DynamicMessage;
    type Error = tonic::Status;
    fn encode(
        &mut self,
        item: Self::Item,
        dst: &mut tonic::codec::EncodeBuf<'_>,
    ) -> Result<(), Self::Error> {
        prost::Message::encode(&item, dst).map_err(|e| tonic::Status::internal(e.to_string()))
    }
}

struct DynamicDecoder(MethodDescriptor);

impl tonic::codec::Decoder for DynamicDecoder {
    type Item = DynamicMessage;
    type Error = tonic::Status;
    fn decode(
        &mut self,
        src: &mut tonic::codec::DecodeBuf<'_>,
    ) -> Result<Option<Self::Item>, Self::Error> {
        let mut message = DynamicMessage::new(self.0.output());
        prost::Message::merge(&mut message, src)
            .map(|()| Some(message))
            .map_err(|e| tonic::Status::internal(e.to_string()))
    }
}
