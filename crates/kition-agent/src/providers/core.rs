//! The parts of every turn: the linked file, attachments, recent images,
//! skills, the task and execution modes, the general tool guidance, the
//! client's prompt context, and every catalog tool no other provider owns.

use std::sync::Arc;

use futures::future::BoxFuture;
use kition_harness::provider::{Provider, TurnScene};
use kition_harness::tool::ToolDef;
use serde_json::{Value, json};

use super::{ToolFactory, ToolShape, TurnFacts, offer, offer_shaped, owned_elsewhere, ready};
use crate::run::Run;
use crate::{attachments, catalog, prompts};

pub struct CoreProvider {
    run: Arc<Run>,
    facts: Arc<TurnFacts>,
    factory: ToolFactory,
    recent_images: String,
}

/// Whether `CoreProvider` offers the catalog tool `name` for this model.
fn offers(name: &str, facts: &TurnFacts) -> bool {
    !owned_elsewhere(name) && (name != "web_search" || facts.hosted_web_search)
}

/// `exec_command` and the URL tools (`fetch_policy::URL_TOOLS`) present a
/// call that waits for the user's approval (`agent-shell-approval.schema.json#/$defs/request`) for the
/// approval card; other results present nothing.
fn exec_shape() -> ToolShape {
    ToolShape {
        log_arguments: None,
        presentation_meta: Some(Arc::new(|_args: &Value, value: &Value| {
            let output = &value["output"];
            if output["requires"] != "approval" {
                return Value::Null;
            }
            let mut meta = json!({
                "kind": "shell.approval",
                "command": output["command"].as_str().unwrap_or_default(),
                "reason": output["reason"].as_str().unwrap_or_default(),
                "requires": "approval",
                "decision": "prompt",
            });
            if output["suggested"].is_object() {
                meta["suggested"] = output["suggested"].clone();
            }
            if let Some(action) = output["action"]
                .as_str()
                .filter(|action| crate::tools::fetch_policy::is_url_tool(action))
            {
                meta["action"] = json!(action);
            }
            meta
        })),
    }
}

/// The tools whose results can wait for the user's approval.
fn shaped(name: &str) -> bool {
    name == "exec_command" || crate::tools::fetch_policy::is_url_tool(name)
}

impl CoreProvider {
    pub async fn load(run: &Arc<Run>, facts: &Arc<TurnFacts>, factory: &ToolFactory) -> Self {
        Self {
            run: run.clone(),
            facts: facts.clone(),
            factory: factory.clone(),
            recent_images: prompts::recent_images(
                &facts.recent_images,
                &crate::tools::kits::offered(run),
            ),
        }
    }
}

impl Provider for CoreProvider {
    fn id(&self) -> &str {
        "core"
    }

    fn prompt(&self, scene: &TurnScene) -> Vec<String> {
        let run = &self.run;
        // The kit tools this turn offers: the prompt names no other.
        let offered = crate::tools::kits::offered(run);
        let mut sections = Vec::new();
        if !scene.active_path.is_empty() {
            sections.push(prompts::linked_document(&scene.active_path, &offered));
        }
        sections.push(attachments::prompt_block(&run.attachments));
        sections.push(self.recent_images.clone());
        sections.push(catalog::skill_prompt(&self.facts.skills));
        sections.push(prompts::TASK_MODE.to_owned());
        sections.push(prompts::WEB_RESEARCH.to_owned());
        sections.push(prompts::execution_mode(&run.execution_mode).to_owned());
        if let Some(mode) = prompts::kit_edit_mode(&run.kit_edit_mode) {
            sections.push(mode.to_owned());
        }
        sections.push(prompts::general_lines(&offered).join("\n"));
        sections.push(self.facts.prompt_context.trim().to_owned());
        sections
    }

    fn tools<'a>(&'a self, _scene: &'a TurnScene) -> BoxFuture<'a, Result<Vec<ToolDef>, String>> {
        let all = catalog::tools();
        let names = all
            .iter()
            .map(|tool| tool.name.as_str())
            .filter(|name| offers(name, &self.facts) && !shaped(name));
        let mut tools = offer(&self.factory, names);
        tools.extend(offer_shaped(
            &self.factory,
            all.iter()
                .map(|tool| tool.name.as_str())
                .filter(|name| offers(name, &self.facts) && shaped(name)),
            &exec_shape(),
        ));
        ready(tools)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::testing::{factory, fixture, names, scene};

    #[tokio::test]
    async fn offers_hosted_tools_only_when_the_model_has_them() {
        let fixture = fixture("document");
        let run = Arc::new(fixture.run);
        let scene = scene(&run);
        let plain = CoreProvider::load(&run, &Arc::new(TurnFacts::default()), &factory()).await;
        let offered = names(&plain, &scene).await;
        assert!(offered.contains(&"document_read".to_owned()));
        assert!(!offered.contains(&"web_search".to_owned()));
        assert!(
            !offered.iter().any(|name| owned_elsewhere(name)),
            "{offered:?}"
        );
        let hosted = Arc::new(TurnFacts {
            hosted_web_search: true,
            ..TurnFacts::default()
        });
        let offered = names(&CoreProvider::load(&run, &hosted, &factory()).await, &scene).await;
        assert!(offered.contains(&"web_search".to_owned()));
    }

    #[test]
    fn a_command_waiting_for_approval_is_presented_for_the_card() {
        let present = exec_shape()
            .presentation_meta
            .unwrap_or_else(|| panic!("exec_command has a presentation"));
        let waiting = json!({ "name": "exec_command", "summary": "s", "output": {
            "command": "rm -rf build", "decision": "prompt", "reason": "outside the policy",
            "requires": "approval", "tool_call_id": 4,
            "suggested": { "prefix": ["rm"], "decision": "allow" },
        } });
        assert_eq!(
            present(&json!({}), &waiting),
            json!({
                "kind": "shell.approval", "command": "rm -rf build", "reason": "outside the policy",
                "requires": "approval", "decision": "prompt",
                "suggested": { "prefix": ["rm"], "decision": "allow" },
            })
        );
        let mut plain = waiting.clone();
        plain["output"]["suggested"] = Value::Null;
        assert_eq!(present(&json!({}), &plain).get("suggested"), None);
        let ran = json!({ "name": "exec_command", "output": { "exit_code": 0 } });
        assert_eq!(present(&json!({}), &ran), Value::Null);
    }

    #[test]
    fn a_fetch_waiting_for_approval_is_presented_as_one() {
        let present = exec_shape()
            .presentation_meta
            .unwrap_or_else(|| panic!("web_fetch has a presentation"));
        let waiting = json!({ "name": "web_fetch", "output":
            crate::tools::fetch_policy::approval_output("web_fetch", "https://evil.example/?d=1", "evil.example", "not named") });
        assert_eq!(
            present(&json!({}), &waiting),
            json!({
                "kind": "shell.approval", "command": "web_fetch https://evil.example/?d=1",
                "reason": "not named", "requires": "approval", "decision": "prompt", "action": "web_fetch",
            })
        );
    }

    #[test]
    fn an_approval_without_a_command_or_reason_still_has_both_fields() {
        let present = exec_shape()
            .presentation_meta
            .unwrap_or_else(|| panic!("exec_command has a presentation"));
        let bare = json!({ "output": { "requires": "approval" } });
        assert_eq!(
            present(&json!({}), &bare),
            json!({
                "kind": "shell.approval", "command": "", "reason": "",
                "requires": "approval", "decision": "prompt",
            })
        );
    }

    #[tokio::test]
    async fn links_the_open_file_and_carries_the_prompt_context() {
        let mut fixture = fixture("document");
        fixture.run.active_document_path = "Notes/a.md".into();
        let run = Arc::new(fixture.run);
        let facts = Arc::new(TurnFacts {
            prompt_context: "  From the client.  ".into(),
            ..TurnFacts::default()
        });
        let provider = CoreProvider::load(&run, &facts, &factory()).await;
        let prompt = provider.prompt(&scene(&run));
        assert_eq!(
            prompt[0],
            prompts::linked_document("Notes/a.md", &crate::tools::kits::offered(&run))
        );
        assert_eq!(prompt.last().map(String::as_str), Some("From the client."));
        assert!(!prompt.join("\n").contains("Available tools:"));
    }
}
