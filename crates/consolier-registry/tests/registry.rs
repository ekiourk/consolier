//! Build a real signed repo in a temp dir, then install/verify/update/mirror.

use std::path::PathBuf;

use consolier_registry::{Repo, Verifier, current_target, install, installed, mirror, update};
use sha2::Digest;

struct TempRepo {
    root: PathBuf,
    pk_b64: String,
    sk: minisign::SecretKey,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn make_repo(version: &str, payload: &[u8]) -> TempRepo {
    let root = std::env::temp_dir().join(format!(
        "consolier-registry-test-{}-{version}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let keypair = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
    let repo = TempRepo {
        root,
        pk_b64: keypair.pk.to_base64(),
        sk: keypair.sk,
    };
    write_version(&repo, version, payload);
    std::fs::write(
        repo.root.join("index.json"),
        r#"{"registry_version":1,"plugins":["demo"]}"#,
    )
    .unwrap();
    repo
}

fn write_version(repo: &TempRepo, version: &str, payload: &[u8]) {
    let target = current_target();
    let rel = format!("plugins/demo/{version}/{target}/consolier-plugin-demo");
    let path = repo.root.join(&rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, payload).unwrap();

    let sig = minisign::sign(None, &repo.sk, std::io::Cursor::new(payload), None, None).unwrap();
    std::fs::write(repo.root.join(format!("{rel}.minisig")), sig.to_string()).unwrap();

    // Merge into (or create) the manifest.
    let manifest_path = repo.root.join("plugins/demo/manifest.json");
    let mut manifest: serde_json::Value = std::fs::read(&manifest_path)
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_else(|| serde_json::json!({"name":"demo","tier":"community","versions":{}}));
    manifest["latest"] = serde_json::json!(version);
    manifest["versions"][version] = serde_json::json!({
        "targets": {target: {"url": rel, "sha256": hex(&sha2::Sha256::digest(payload))}}
    });
    std::fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
}

#[tokio::test]
async fn install_verifies_signature_and_updates() {
    let repo_dir = make_repo("0.1.0", b"#!/bin/sh\necho v1\n");
    let repo = Repo(repo_dir.root.display().to_string());
    let dest = repo_dir.root.join("dest");

    // Signed install succeeds with the right key.
    let verifier = Verifier::new(std::slice::from_ref(&repo_dir.pk_b64), false).unwrap();
    let (binary, version) = install(&repo, &verifier, "demo", None, &dest)
        .await
        .unwrap();
    assert_eq!(version, "0.1.0");
    assert!(binary.is_file());
    assert_eq!(
        installed(&dest),
        vec![("demo".to_string(), "0.1.0".to_string())]
    );

    // The wrong key is rejected.
    let other = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
    let bad = Verifier::new(&[other.pk.to_base64()], false).unwrap();
    let err = install(&repo, &bad, "demo", None, &dest).await.unwrap_err();
    assert!(err.to_string().contains("signature"), "{err}");

    // No key + no allow_unsigned is refused; allow_unsigned passes on sha256.
    let none = Verifier::new(&[], false).unwrap();
    assert!(install(&repo, &none, "demo", None, &dest).await.is_err());
    let lax = Verifier::new(&[], true).unwrap();
    install(&repo, &lax, "demo", None, &dest).await.unwrap();

    // A newer version appears; update reinstalls it.
    write_version(&repo_dir, "0.2.0", b"#!/bin/sh\necho v2\n");
    let updated = update(&repo, &verifier, &dest).await.unwrap();
    assert_eq!(
        updated,
        vec![("demo".into(), "0.1.0".into(), "0.2.0".into())]
    );
    assert_eq!(
        installed(&dest),
        vec![("demo".to_string(), "0.2.0".to_string())]
    );

    // Tampering breaks sha256.
    let target = current_target();
    std::fs::write(
        repo_dir
            .root
            .join(format!("plugins/demo/0.2.0/{target}/consolier-plugin-demo")),
        b"evil",
    )
    .unwrap();
    let err = install(&repo, &lax, "demo", Some("0.2.0"), &dest)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("sha256"), "{err}");

    // Mirror copies the whole tree; install works from the mirror.
    write_version(&repo_dir, "0.2.0", b"#!/bin/sh\necho v2\n"); // restore
    let mirror_dir = repo_dir.root.join("mirror");
    let files = mirror(&repo, &mirror_dir).await.unwrap();
    assert!(files >= 6, "mirrored {files} files");
    let mirrored = Repo(mirror_dir.display().to_string());
    let dest2 = repo_dir.root.join("dest2");
    install(&mirrored, &verifier, "demo", None, &dest2)
        .await
        .unwrap();

    std::fs::remove_dir_all(&repo_dir.root).ok();
}
