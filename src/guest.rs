//! Shared SQL presentation, completion and formatting for the selected dialect.

use crate::completion::complete;
use nanobug_plugin_sdk::{
    DocumentSnapshot, Input, Output, PluginEvent, Service, ServiceRequest, ServiceResult,
    export_plugin,
    language::{DocumentFeatures, HIGHLIGHT_QUERY_PREFIX, SyntaxQuery},
};

/// Capture query shared by all dialects of the tree-sitter-sequel grammar.
const QUERY: &str = include_str!("../sql.scm");
/// Continuation token for the visible document features.
const PRESENT: u32 = 1;
/// Continuation token for diagnostics from the shared grammar.
const DIAGNOSE: u32 = 2;

export_plugin!(event);

/// Handle requests using the selected profile for the readable input document.
fn event(input: Input) -> Output {
    let (Some(document), Some(dialect)) = (input.document, input.document_profile) else {
        return Output::default();
    };
    match input.event {
        PluginEvent::Open | PluginEvent::DocumentChanged => syntax(PRESENT, true),
        PluginEvent::Diagnose if dialect != "generic" => syntax(DIAGNOSE, false),
        PluginEvent::Complete { offset } => Output {
            completion_items: complete(&document.text, offset, &dialect),
            ..Output::default()
        },
        PluginEvent::Format {
            selection: None, ..
        } => crate::format::format(&document),
        PluginEvent::Format { .. } => {
            crate::format::format_error("This formatter works on the whole document.")
        }
        PluginEvent::ServiceResult { result } => resume(&document, result),
        _ => Output::default(),
    }
}

/// Query SQL captures and optionally include highlighting for the `token` continuation.
fn syntax(token: u32, highlight: bool) -> Output {
    let query = if highlight {
        format!("{HIGHLIGHT_QUERY_PREFIX}{QUERY}")
    } else {
        QUERY.into()
    };
    wait(
        token,
        Service::QuerySyntax {
            language: "sql".into(),
            query,
        },
    )
}

/// Keep the original request open for the host's `operation` identified by `token`.
fn wait(token: u32, operation: Service) -> Output {
    Output {
        services: vec![ServiceRequest { token, operation }],
        await_service: true,
        ..Output::default()
    }
}

/// Convert a syntax `result` for the same `document` into editor output.
fn resume(document: &DocumentSnapshot, result: ServiceResult) -> Output {
    let value = match result.value {
        Ok(value) => value,
        Err(message) => {
            return Output {
                message,
                ..Output::default()
            };
        }
    };
    let Ok(mut parsed) = serde_json::from_value::<SyntaxQuery>(value) else {
        return Output::default();
    };
    if (parsed.opening, parsed.revision) != (document.opening, document.revision) {
        return Output::default();
    }
    match result.token {
        PRESENT => Output {
            document_features: Some(DocumentFeatures::from_captures(
                &document.text,
                parsed.captures,
            )),
            ..Output::default()
        },
        DIAGNOSE => {
            for diagnostic in &mut parsed.diagnostics {
                diagnostic.message.insert_str(0, "Shared SQL parser: ");
            }
            Output {
                diagnostics: parsed.diagnostics,
                ..Output::default()
            }
        }
        _ => Output::default(),
    }
}
