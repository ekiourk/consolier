use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use consolier_core::{CallCtx, Connector, ConnectorError};
use consolier_spec::{NetCall, NetOp};
use serde_json::{Value, json};

pub struct NetConnector;

#[async_trait]
impl Connector for NetConnector {
    fn kind(&self) -> &'static str {
        "net"
    }

    async fn execute(&self, payload: Value, ctx: &CallCtx) -> Result<Value, ConnectorError> {
        let call: NetCall =
            serde_json::from_value(payload).map_err(|e| ConnectorError::Failed(e.to_string()))?;
        let work = async {
            match call.op {
                NetOp::Tcp => tcp(&call.target).await,
                NetOp::Dns => dns(&call.target).await,
                NetOp::Tls => tls(&call.target).await,
                NetOp::HttpPing => http_ping(&call.target).await,
            }
        };
        let timeout = call.timeout.map(|t| t.0).or(ctx.timeout);
        let result = match timeout {
            Some(t) => tokio::time::timeout(t, work)
                .await
                .unwrap_or_else(|_| json!({"success": false, "error": "timed out"})),
            None => work.await,
        };
        Ok(result)
    }
}

async fn tcp(target: &str) -> Value {
    let started = Instant::now();
    match tokio::net::TcpStream::connect(target).await {
        Ok(stream) => json!({
            "success": true,
            "connected": true,
            "remote_addr": stream.peer_addr().map(|a| a.to_string()).unwrap_or_default(),
            "duration_ms": started.elapsed().as_millis() as u64,
        }),
        Err(e) => json!({"success": false, "connected": false, "error": e.to_string()}),
    }
}

async fn dns(host: &str) -> Value {
    let resolver = match hickory_resolver::TokioResolver::builder_tokio() {
        Ok(builder) => match builder.build() {
            Ok(r) => r,
            Err(e) => return json!({"success": false, "error": format!("resolver: {e}")}),
        },
        Err(e) => return json!({"success": false, "error": format!("resolver: {e}")}),
    };
    match resolver.lookup_ip(host).await {
        Ok(lookup) => {
            let addresses: Vec<String> = lookup.iter().map(|ip| ip.to_string()).collect();
            json!({"success": !addresses.is_empty(), "addresses": addresses})
        }
        Err(e) => json!({"success": false, "addresses": [], "error": e.to_string()}),
    }
}

async fn http_ping(url: &str) -> Value {
    let started = Instant::now();
    let client = match reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .build()
    {
        Ok(c) => c,
        Err(e) => return json!({"success": false, "error": e.to_string()}),
    };
    match client.get(url).send().await {
        Ok(resp) => json!({
            "success": resp.status().is_success(),
            "status": resp.status().as_u16(),
            "duration_ms": started.elapsed().as_millis() as u64,
        }),
        Err(e) => json!({"success": false, "error": e.to_string()}),
    }
}

/// Inspect the server certificate without verifying it — an expired or
/// self-signed cert is a finding, not a connection error.
async fn tls(target: &str) -> Value {
    let Some((host, _port)) = target.rsplit_once(':') else {
        return json!({"success": false, "error": "tls target must be host:port"});
    };
    let server_name = match rustls_pki_types::ServerName::try_from(host.to_string()) {
        Ok(n) => n,
        Err(e) => return json!({"success": false, "error": format!("bad server name: {e}")}),
    };
    let builder = match rustls::ClientConfig::builder_with_provider(Arc::new(ring_provider()))
        .with_safe_default_protocol_versions()
    {
        Ok(b) => b,
        Err(e) => return json!({"success": false, "error": format!("tls setup: {e}")}),
    };
    let config = builder
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(NoVerify))
        .with_no_client_auth();
    let connector = tokio_rustls::TlsConnector::from(Arc::new(config));

    let stream = match tokio::net::TcpStream::connect(target).await {
        Ok(s) => s,
        Err(e) => return json!({"success": false, "error": e.to_string()}),
    };
    let tls_stream = match connector.connect(server_name, stream).await {
        Ok(s) => s,
        Err(e) => return json!({"success": false, "error": format!("handshake: {e}")}),
    };
    let (_, session) = tls_stream.get_ref();
    let Some(cert) = session.peer_certificates().and_then(|c| c.first()) else {
        return json!({"success": false, "error": "no peer certificate"});
    };
    match x509_parser::parse_x509_certificate(cert.as_ref()) {
        Ok((_, parsed)) => {
            let not_after = parsed.validity().not_after.timestamp();
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            json!({
                "success": true,
                "subject": parsed.subject().to_string(),
                "issuer": parsed.issuer().to_string(),
                "not_after": parsed.validity().not_after.to_string(),
                "days_until_expiry": (not_after - now) / 86_400,
            })
        }
        Err(e) => json!({"success": false, "error": format!("certificate parse: {e}")}),
    }
}

/// rustls deprecates its ring provider for lacking post-quantum algorithms.
/// This probe only reads the server's certificate and sends no data, so ring
/// is enough and avoids building a second crypto library.
#[allow(deprecated)]
fn ring_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

#[derive(Debug)]
struct NoVerify;

impl rustls::client::danger::ServerCertVerifier for NoVerify {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls_pki_types::CertificateDer<'_>,
        _intermediates: &[rustls_pki_types::CertificateDer<'_>],
        _server_name: &rustls_pki_types::ServerName<'_>,
        _ocsp: &[u8],
        _now: rustls_pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls_pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rustls_pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        ring_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}
