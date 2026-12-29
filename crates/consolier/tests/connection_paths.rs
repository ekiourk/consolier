//! File paths on connections are relative to the deck, unless absolute.

use consolier_spec::{Connection, Deck};
use serde_json::json;

/// `ca_bundle` and `descriptor_set` as used by a deck in `/deck`.
fn resolved(path: &str) -> [String; 2] {
    let mut deck = Deck {
        root: "/deck".into(),
        meta: serde_json::from_value(json!({"name": "t", "connections": {
            "web": {"type": "http", "base_url": "https://example.test", "ca_bundle": path},
            "rpc": {"type": "grpc", "endpoint": "example.test:1", "descriptor_set": path},
        }}))
        .unwrap(),
        sections: vec![],
    };
    consolier::resolve_connections(&mut deck).unwrap();
    let Connection::Http { ca_bundle, .. } = &deck.meta.connections["web"] else {
        panic!("web is not http")
    };
    let Connection::Grpc { descriptor_set, .. } = &deck.meta.connections["rpc"] else {
        panic!("rpc is not grpc")
    };
    [ca_bundle.clone().unwrap(), descriptor_set.clone().unwrap()]
}

#[test]
fn absolute_path_from_a_reference_is_kept() {
    assert_eq!(resolved("${cmd:echo /etc/x.pem}"), ["/etc/x.pem"; 2]);
}

#[test]
fn relative_path_from_a_reference_is_relative_to_the_deck() {
    assert_eq!(
        resolved("${cmd:echo certs/x.pem}"),
        ["/deck/certs/x.pem"; 2]
    );
}

#[test]
fn plain_relative_path_is_relative_to_the_deck() {
    assert_eq!(resolved("certs/x.pem"), ["/deck/certs/x.pem"; 2]);
}
