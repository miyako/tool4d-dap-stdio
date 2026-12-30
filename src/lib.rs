// Transport trait methods are written as explicit RPITIT (`fn -> impl
// Future + Send`) rather than `async fn` so the `Send` bound is part of
// the trait contract; clippy's manual_async_fn suggestion would weaken it.
#![allow(clippy::manual_async_fn)]

pub mod audit;
pub mod cli;
pub mod config;
pub mod core;
pub mod daemon;
pub mod dap;
pub mod diagnostics;
pub mod http;
pub mod mcp;
pub mod process;
pub mod proxy;
pub mod scenario;
pub mod security;
pub mod source_map;
pub mod transport;
