//! The locale Kition gives the programs it starts. In a test program of its own: it starts programs, which
//! for a moment hold the ports other tests of the process have open.

use kition_desktop::locale::utf8_locale;

/// The value of a variable in `given`; empty when it has none.
fn given_by<'a>(given: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> String + 'a {
    move |key| {
        let found = given.iter().find(|(name, _)| *name == key);
        found
            .map(|(_, value)| (*value).to_owned())
            .unwrap_or_default()
    }
}

/// Asked of the system, which knows the names it has: one it does not know leaves programs in ASCII.
#[cfg(unix)]
#[test]
fn a_program_started_from_an_app_without_a_locale_works_in_utf8() {
    for given in [&[][..], &[("LANG", ""), ("LC_ALL", "")][..]] {
        let output = std::process::Command::new("locale")
            .arg("charmap")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .envs(given.iter().copied())
            .envs(utf8_locale(given_by(given)))
            .output()
            .unwrap_or_else(|error| panic!("{error}"));
        let charmap = String::from_utf8_lossy(&output.stdout);
        assert_eq!(charmap.trim(), "UTF-8", "{given:?}");
    }
}

#[test]
fn the_person_s_own_locale_stays() {
    for own in [
        ("LANG", "zh_CN.UTF-8"),
        ("LC_CTYPE", "UTF-8"),
        ("LC_ALL", "C"),
    ] {
        assert_eq!(utf8_locale(given_by(&[own])), None, "{own:?}");
    }
}
