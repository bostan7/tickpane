//! Notion's API (version 2026-03-11, with data sources) as the Notion source
//! uses it: an HTTP client that keeps to Notion's request limits, and the
//! pure functions that turn Notion's schemas, pages, dates and blocks into
//! Tickpane's task model and back. `source::notion` puts them behind the
//! `Source` trait.

pub mod blocks;
pub mod client;
pub mod dates;
pub mod mapping;
pub mod pages;

/// Against the Notion mock; ignored unless asked for (`-- --ignored notion_mock`).
#[cfg(test)]
mod mock;
