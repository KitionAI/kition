//! The text encoding of the programs Kition starts.

/// What Kition adds to its own environment, and so to that of every program it starts, when the computer gave
/// it no locale; `var` says a variable's value, empty when it has none. An app started from Finder or the Dock
/// has none, which a terminal always sets: macOS's `pbcopy` then takes the UTF-8 it is given for Mac Roman,
/// and what an agent in a terminal copied is garbled wherever it is pasted. `None` when there is a locale: the
/// person's own stays. Only the encoding is set, not the language programs speak.
pub fn utf8_locale(var: impl Fn(&str) -> String) -> Option<(&'static str, &'static str)> {
    let given = ["LC_ALL", "LC_CTYPE", "LANG"]
        .into_iter()
        .any(|name| !var(name).is_empty());
    // Windows programs do not take their encoding from the environment.
    if given || cfg!(windows) {
        return None;
    }
    // A name every macOS has; Linux has `C.UTF-8` whatever languages are installed.
    let utf8 = if cfg!(target_os = "macos") {
        "en_US.UTF-8"
    } else {
        "C.UTF-8"
    };
    Some(("LC_CTYPE", utf8))
}
