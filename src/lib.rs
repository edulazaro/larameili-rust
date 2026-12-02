//! Eloquent-style models for Meilisearch, for Laravel Rust. Treat a Meilisearch index as your
//! database: find, search (keyword or hybrid), save and delete documents through a model, with the
//! index settings declared in code.
//!
//! Laravel Scout mirrors a model into a search index. Larameili is for the other case: documents that
//! live in Meilisearch as their primary store, with an Active Record API on top.
//!
//! ```ignore
//! use larameili::Meili;
//!
//! impl Meili for Article {
//!     const INDEX: &'static str = "articles";
//!     const FILTERABLE: &'static [&'static str] = &["status", "author_id"];
//! }
//!
//! let article = Article::find("abc").await?;
//! let hits = Article::query().where_("status", "published").search("meilisearch").await?;
//! ```
//!
//! It is the port of the PHP package [`edulazaro/larameili`](https://github.com/edulazaro/larameili)
//! to Laravel Rust 0.1 (beta), and its API follows the framework's changes until 1.0.

pub mod casts;
pub mod client;
pub mod config;
pub mod console;
pub mod error;
pub mod meili;
pub mod provider;
pub mod query;
pub mod relations;

pub use client::{Client, Index, SearchResult, Task};
pub use config::LarameiliConfig;
pub use error::{LarameiliError, Result};
pub use meili::{Geo, Meili};
pub use provider::{Indexes, LarameiliServiceProvider};
pub use query::{MeiliQuery, WithQuery};
pub use relations::BelongsToEloquent;
