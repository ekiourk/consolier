use std::path::Path;

/// The shipped deck is the spec's conformance suite: it must always validate.
#[test]
fn linux_host_deck_validates() {
    let deck_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../decks/linux-host");
    let outcome = consolier::validate_deck(&deck_dir, None).expect("deck loads");
    let errors: Vec<String> = outcome
        .diagnostics
        .iter()
        .map(ToString::to_string)
        .collect();
    assert!(
        errors.is_empty(),
        "linux-host deck has diagnostics (the dogfood deck must be clean, warnings included):\n{}",
        errors.join("\n")
    );
}

#[test]
fn unknown_fields_are_rejected_with_location() {
    let dir = std::env::temp_dir().join(format!("consolier-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("deck.yaml"), "name: t\nnope: 1\n").unwrap();
    let err = consolier::validate_deck(&dir, None).unwrap_err();
    let msg = format!("{err:#}");
    std::fs::remove_dir_all(&dir).ok();
    assert!(msg.contains("nope"), "message should name the field: {msg}");
    assert!(msg.contains(":2:"), "message should carry line 2: {msg}");
}
