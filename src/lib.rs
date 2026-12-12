//! Unified SQL language plugin.
#![cfg(any(target_arch = "wasm32", test))]

#[cfg(not(feature = "legacy-format"))]
mod completion;
mod format;
#[cfg(all(target_arch = "wasm32", not(feature = "legacy-format")))]
mod guest;
#[cfg(not(feature = "legacy-format"))]
mod keywords;

/// Previous packages await a whole-document formatter. This guest never calls the host.
#[cfg(all(target_arch = "wasm32", feature = "legacy-format"))]
mod legacy {
    use nanobug_plugin_sdk::{Input, Output, PluginEvent, export_plugin};
    export_plugin!(event);
    fn event(input: Input) -> Output {
        match (input.event, input.document) {
            (
                PluginEvent::Format {
                    selection: None, ..
                },
                Some(doc),
            ) => crate::format::format(&doc),
            _ => crate::format::format_error("This formatter works on the whole document."),
        }
    }
}
