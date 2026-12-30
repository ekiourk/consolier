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

/// `r` refreshes in every view, and so on.
#[test]
fn shipped_decks_leave_the_keys_of_the_views_alone() {
    let decks = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../decks");
    let mut actions = 0;
    for entry in std::fs::read_dir(decks).unwrap() {
        let deck = consolier::validate_deck(&entry.unwrap().path(), None).unwrap();
        let found: Vec<String> = deck.diagnostics.iter().map(|d| d.to_string()).collect();
        assert_eq!(found, [""; 0]);
        let deck = deck.deck;
        for view in deck.sections.iter().flat_map(|s| &s.section.views) {
            for action in &view.actions {
                let taken = ["r", "/", "s", "S"].contains(&&action.key[..]);
                assert!(
                    !taken,
                    "{}: {} runs {}",
                    deck.meta.name, action.key, action.run
                );
                actions += 1;
            }
        }
    }
    assert!(actions > 0);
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
