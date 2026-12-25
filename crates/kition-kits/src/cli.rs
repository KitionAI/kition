// Copied from kition-sdk crates/kition-kits/src/cli.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The command lines of `kition-kits` (`serve`) and `kition-kits-mcp`, shared with `kition`
//! (`kition serve`, `kition mcp`), which runs the same code.

pub mod mcp;
pub mod serve;

/// The fonts installed on this machine, for its kits (`--no-system-fonts` lends none): what a
/// document names is then drawn as its reader sees it in other programs, and alike by the editor's
/// page and by a kit without one, which are lent the same ([`crate::KitManager::with_fonts`]). They
/// are looked through once, when the first kit asks.
fn system_fonts(lend: bool) -> Option<std::sync::Arc<dyn kition_kit_host::FontSource>> {
    lend.then(|| std::sync::Arc::new(kition_kit_host::SystemFonts::new()) as _)
}
