macro_rules! define_icons {
    ($list:ident { $($const_name:ident => ($slug:literal, $glyph:literal)),* $(,)? }) => {
        $(pub const $const_name: &str = $glyph;)*
        pub const $list: &[(&str, &str)] = &[$(($slug, $const_name)),*];
    };
}

define_icons!(SHARED {
    OFFLINE => ("offline", "unplug"),
    WARNING => ("warning", "triangle-alert"),
    UPDATE_AVAILABLE => ("update_available", "download"),
    MEH => ("meh", "meh-face"),
    MEH_ASLEEP => ("meh_asleep", "meh-face-asleep"),
    PROJECT => ("project", "folder"),
    SPACE => ("space", "layers"),
    CHAT => ("chat", "message-circle"),
    SANDBOX => ("sandbox", "box"),
    DEVICE => ("device", "server"),
    COMPUTER => ("computer", "laptop"),
    PROFILE => ("profile", "circle-user"),
    CONNECTOR => ("connector", "plug"),
    SKILL => ("skill", "book-open"),
    VOCABULARY => ("vocabulary", "book-open"),
    EXTENSIONS => ("extensions", "puzzle"),
    UNKNOWN => ("unknown", "puzzle"),
    NOTIFICATIONS => ("notifications", "bell"),
    AUTOMATIONS => ("automations", "clock"),
    ACTIVITY => ("activity", "chart-column"),
    CHART => ("chart", "chart-column"),
    SETTINGS => ("settings", "settings"),
    KEY => ("key", "key-round"),
    SIGN_IN => ("sign_in", "key-round"),
    EXPERIMENTAL => ("experimental", "flask-conical"),
});

define_icons!(DESKTOP_ONLY {
    UPDATING => ("updating", "updating"),
});
