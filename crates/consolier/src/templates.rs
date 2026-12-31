//! Decks that are part of the program.

/// The files of `decks/demo`: name and content.
pub const DEMO: &[(&str, &str)] = &[
    ("deck.yaml", include_str!("../../../decks/demo/deck.yaml")),
    (
        "1-dashboard.yaml",
        include_str!("../../../decks/demo/1-dashboard.yaml"),
    ),
    (
        "2-results.yaml",
        include_str!("../../../decks/demo/2-results.yaml"),
    ),
    (
        "3-forms.yaml",
        include_str!("../../../decks/demo/3-forms.yaml"),
    ),
    (
        "4-outcomes.yaml",
        include_str!("../../../decks/demo/4-outcomes.yaml"),
    ),
];

/// The files of `decks/kubernetes`.
pub const KUBERNETES: &[(&str, &str)] = &[
    (
        "deck.yaml",
        include_str!("../../../decks/kubernetes/deck.yaml"),
    ),
    (
        "service.yaml",
        include_str!("../../../decks/kubernetes/service.yaml"),
    ),
];

/// The files of `decks/cloudflare`.
pub const CLOUDFLARE: &[(&str, &str)] = &[
    (
        "deck.yaml",
        include_str!("../../../decks/cloudflare/deck.yaml"),
    ),
    (
        "website.yaml",
        include_str!("../../../decks/cloudflare/website.yaml"),
    ),
];
