//! What each window on the screen is called: in its title bar, and where macOS lists the windows (the
//! Window menu, the Dock).

use std::path::Path;

use crate::windows::Windows;

/// The windows by the name of their workspace's folder; two of one name also say the folder each
/// is in.
pub fn labelled<K: Clone + Ord>(shown: Vec<(K, String)>) -> Vec<(K, String)> {
    let name = |workspace: &str| {
        Path::new(workspace)
            .file_name()
            .map_or("Kition".to_owned(), |name| {
                name.to_string_lossy().into_owned()
            })
    };
    let names: Vec<String> = shown.iter().map(|(_, workspace)| name(workspace)).collect();
    let mut windows: Vec<(K, String)> = shown
        .iter()
        .zip(&names)
        .map(|((window, workspace), own)| {
            let alone = names.iter().filter(|other| *other == own).count() == 1;
            let folder = Path::new(workspace)
                .parent()
                .filter(|_| !alone)
                .map(|folder| format!(" \u{2014} {}", folder.display()));
            (
                window.clone(),
                format!("{own}{}", folder.unwrap_or_default()),
            )
        })
        .collect();
    windows.sort_by_key(|(window, label)| (label.to_lowercase(), window.clone()));
    windows
}

/// The title of every window on the screen, by its label: its workspace, then the document of the tab
/// in front. Where no menu bar says Kition's name, the title ends with it.
pub fn titles(windows: &Windows) -> Vec<(String, String)> {
    let shown = windows.on_screen();
    let documents: Vec<(String, String)> = shown
        .iter()
        .map(|desktop| (desktop.label.clone(), desktop.document()))
        .collect();
    labelled(
        shown
            .iter()
            .map(|desktop| (desktop.label.clone(), desktop.active_workspace()))
            .collect(),
    )
    .into_iter()
    .map(|(label, mut title)| {
        let document = documents.iter().find(|(window, _)| *window == label);
        if let Some((_, document)) = document.filter(|(_, document)| !document.is_empty()) {
            title = format!("{title} \u{2013} {document}");
        }
        if !cfg!(target_os = "macos") && title != "Kition" {
            title.push_str(" \u{2013} Kition");
        }
        (label, title)
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::tests::kition;

    fn show(windows: &Windows, label: &str, workspace: &str, document: &str) {
        let desktop = windows.of(label).unwrap_or_else(|| panic!("no {label}"));
        desktop.show_workspace(workspace);
        desktop.show_document(document);
        windows.in_front(label);
    }

    /// The titles without what other systems than macOS add.
    fn shown(windows: &Windows) -> Vec<(String, String)> {
        titles(windows)
            .into_iter()
            .map(|(label, title)| {
                let own = title.strip_suffix(" \u{2013} Kition").unwrap_or(&title);
                assert!(cfg!(target_os = "macos") || title == "Kition" || own != title);
                (label, own.to_owned())
            })
            .collect()
    }

    fn named(rows: &[(&str, &str)]) -> Vec<(String, String)> {
        rows.iter()
            .map(|(label, title)| ((*label).to_owned(), (*title).to_owned()))
            .collect()
    }

    #[test]
    fn every_open_window_has_a_title_of_its_own() {
        let data = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let windows = kition(data.path(), &["main", "workspace-1", "workspace-2"]);
        assert_eq!(shown(&windows), [], "no window is on the screen yet");
        show(&windows, "main", "", "");
        show(&windows, "workspace-1", "/clients/b/site", "plan.kidoc");
        show(&windows, "workspace-2", "/clients/a/site", "plan.kidoc");
        assert_eq!(
            shown(&windows),
            named(&[
                ("main", "Kition"),
                (
                    "workspace-2",
                    "site \u{2014} /clients/a \u{2013} plan.kidoc"
                ),
                (
                    "workspace-1",
                    "site \u{2014} /clients/b \u{2013} plan.kidoc"
                ),
            ])
        );
    }

    #[test]
    fn a_title_follows_the_workspace_and_the_document() {
        let data = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let windows = kition(data.path(), &["main"]);
        for (workspace, document, title) in [
            ("/Users/alice/notes", "", "notes"),
            (
                "/Users/alice/notes",
                "周报.kidoc",
                "notes \u{2013} 周报.kidoc",
            ),
            (
                "/Users/alice/notes",
                "Budget.kisheet",
                "notes \u{2013} Budget.kisheet",
            ),
            ("/Users/alice/Client Work", "", "Client Work"),
            ("", "", "Kition"),
        ] {
            show(&windows, "main", workspace, document);
            assert_eq!(shown(&windows), named(&[("main", title)]));
        }
    }

    #[test]
    fn a_closed_window_is_no_longer_named() {
        let data = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let windows = kition(data.path(), &["main", "workspace-1"]);
        show(&windows, "main", "/a/site", "");
        show(&windows, "workspace-1", "/b/site", "");
        assert_eq!(shown(&windows).len(), 2);
        windows.remove("workspace-1");
        // Nor does the other one still say its folder.
        assert_eq!(shown(&windows), named(&[("main", "site")]));
        windows.off_screen("main");
        assert_eq!(shown(&windows), []);
    }

    #[test]
    fn two_workspaces_of_one_name_say_their_folders() {
        let windows = labelled(vec![
            (1, "/clients/b/site".into()),
            (2, "/clients/a/site".into()),
            (3, "/clients/a".into()),
        ]);
        let labels: Vec<_> = windows
            .iter()
            .map(|(window, label)| (*window, label.as_str()))
            .collect();
        assert_eq!(
            labels,
            [
                (3, "a"),
                (2, "site \u{2014} /clients/a"),
                (1, "site \u{2014} /clients/b")
            ]
        );
    }
}
