//! Unified SQL language plugin.

#![cfg(any(target_arch = "wasm32", test))]

mod completion;
#[cfg(target_arch = "wasm32")]
mod guest;
mod keywords;
