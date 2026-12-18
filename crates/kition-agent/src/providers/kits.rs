//! The tools of every kit installed in this runtime. A kit's linked-file
//! guidance stays in `prompts::linked_document`, which `CoreProvider` sends.

use std::sync::Arc;

use futures::future::BoxFuture;
use kition_harness::provider::{Provider, TurnScene};
use kition_harness::tool::ToolDef;

use super::{ToolFactory, offer, ready};
use crate::run::Run;
use crate::tools::kits;

pub struct KitsProvider {
    run: Arc<Run>,
    factory: ToolFactory,
}

impl KitsProvider {
    pub fn new(run: &Arc<Run>, factory: &ToolFactory) -> Self {
        Self {
            run: run.clone(),
            factory: factory.clone(),
        }
    }
}

impl Provider for KitsProvider {
    fn id(&self) -> &str {
        "kits"
    }

    fn tools<'a>(&'a self, _scene: &'a TurnScene) -> BoxFuture<'a, Result<Vec<ToolDef>, String>> {
        let unavailable = kits::unavailable(&self.run);
        let defs = kits::tool_defs();
        let names = defs
            .iter()
            .map(|tool| tool.name.as_str())
            .filter(|name| !unavailable.iter().any(|missing| missing == name));
        ready(offer(&self.factory, names))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::TurnFacts;
    use crate::providers::core::CoreProvider;
    use crate::providers::testing::{factory, fixture, fixture_with_kits, names, scene};

    #[tokio::test]
    async fn offers_no_kit_tools_without_installed_kits() {
        let run = Arc::new(fixture("document").run);
        let provider = KitsProvider::new(&run, &factory());
        assert!(names(&provider, &scene(&run)).await.is_empty());
        assert!(provider.prompt(&scene(&run)).is_empty());
    }

    /// The Slide kit without its headless executable.
    fn slide_without_executable(dir: &std::path::Path) -> kition_kits::KitManager {
        kition_kits::definitions::fixture_kits();
        let slide = kition_kits::definitions::known()
            .into_iter()
            .find(|kit| kit.id == "kit.slide")
            .unwrap_or_else(|| panic!("the fixture kits have Slide"));
        kition_kits::KitManager::new(Some(dir.to_path_buf()), vec![(slide, None)])
    }

    /// Kition Desktop ships every kit's editor and no headless executable (regressions/
    /// issue-editor-only-kit-tools): a runtime that shows kits in editors offers a kit's tools
    /// that run on its open editor, and its prompt names no kit tool it does not offer.
    #[tokio::test]
    async fn offers_a_kits_editor_tools_when_the_runtime_shows_kits_in_editors() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let kits = slide_without_executable(dir.path()).with_editors();
        let mut fixture = fixture_with_kits("document", Some(kits));
        fixture.run.active_document_path = "talks/Launch.pptx".into();
        let run = Arc::new(fixture.run);
        let offered = names(&KitsProvider::new(&run, &factory()), &scene(&run)).await;
        for tool in [
            "slide_inspect",
            "slide_commands",
            "slide_run",
            "slide_check",
        ] {
            assert!(offered.contains(&tool.to_owned()), "{tool}: {offered:?}");
        }
        assert!(
            !offered.contains(&"slide_create".to_owned()),
            "creating a file needs the headless kit: {offered:?}"
        );
        let core = CoreProvider::load(&run, &Arc::new(TurnFacts::default()), &factory()).await;
        let prompt = core.prompt(&scene(&run)).join("\n");
        assert!(
            prompt.contains("slide_inspect") && prompt.contains("slide_run"),
            "{prompt}"
        );
        for tool in crate::tools::kits::tool_defs() {
            assert!(
                offered.contains(&tool.name) || !prompt.contains(&tool.name),
                "the prompt names {}, which is not offered",
                tool.name
            );
        }

        // The same kit in a runtime without editors offers nothing, and its prompt names no kit tool.
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let mut fixture = fixture_with_kits("document", Some(slide_without_executable(dir.path())));
        fixture.run.active_document_path = "talks/Launch.pptx".into();
        let run = Arc::new(fixture.run);
        assert!(
            names(&KitsProvider::new(&run, &factory()), &scene(&run))
                .await
                .is_empty()
        );
        let core = CoreProvider::load(&run, &Arc::new(TurnFacts::default()), &factory()).await;
        let prompt = core.prompt(&scene(&run)).join("\n");
        for tool in crate::tools::kits::tool_defs() {
            assert!(
                !prompt.contains(&tool.name),
                "the prompt names {}, which is not offered: {prompt}",
                tool.name
            );
        }
    }

    /// Kition Agent opens a closed file itself (`show_document`), as an agent on this computer
    /// does through `kition-context`: offered beside the kit tools of a runtime that shows kits in
    /// editors, never without them.
    #[tokio::test]
    async fn offers_show_document_beside_a_kits_editor_tools() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let kits = slide_without_executable(dir.path()).with_editors();
        let run = Arc::new(fixture_with_kits("document", Some(kits)).run);
        let offered = names(&KitsProvider::new(&run, &factory()), &scene(&run)).await;
        assert!(offered.contains(&"show_document".to_owned()), "{offered:?}");
        let missing =
            crate::tools::kits::show(&run, &serde_json::json!({ "path": "talks/None.pptx" }))
                .await
                .err()
                .unwrap_or_else(|| panic!("a missing file was opened"));
        assert!(
            missing.message.contains("talks/None.pptx"),
            "{}",
            missing.message
        );

        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let run =
            Arc::new(fixture_with_kits("document", Some(slide_without_executable(dir.path()))).run);
        let offered = names(&KitsProvider::new(&run, &factory()), &scene(&run)).await;
        assert!(
            !offered.contains(&"show_document".to_owned()),
            "{offered:?}"
        );
    }
}
