#![allow(dead_code)]

use std::sync::atomic::{AtomicU32, Ordering};

use larameili::{Geo, LarameiliConfig, LarameiliServiceProvider, Meili};
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// The Meilisearch the tests talk to. The suite needs a real server: set `MEILISEARCH_HOST` and
/// `MEILISEARCH_KEY`, as the CI workflow does.
pub fn host() -> String {
    std::env::var("MEILISEARCH_HOST").unwrap_or_else(|_| "http://localhost:7700".to_owned())
}

pub fn key() -> String {
    std::env::var("MEILISEARCH_KEY").unwrap_or_else(|_| "masterKey".to_owned())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Draft,
    Published,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Article {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub body: Option<String>,
    pub status: Status,
    pub author_id: i64,
    #[serde(default, with = "larameili::casts::datetime::option")]
    pub published_at: Option<laravel::time::Timestamp>,
    #[serde(default)]
    pub view_count: i64,
    #[serde(default, with = "larameili::casts::array")]
    pub tags: Vec<String>,
}

impl Meili for Article {
    const INDEX: &'static str = "articles";
    const SEARCHABLE: &'static [&'static str] = &["title", "body"];
    const FILTERABLE: &'static [&'static str] = &["status", "author_id"];
    const SORTABLE: &'static [&'static str] = &["published_at", "view_count"];
    const SYNONYMS: &'static [(&'static str, &'static [&'static str])] = &[("js", &["javascript"])];
}

pub fn article(id: &str, title: &str, status: Status, author_id: i64, view_count: i64) -> Article {
    Article {
        id: id.to_owned(),
        title: title.to_owned(),
        body: None,
        status,
        author_id,
        published_at: None,
        view_count,
        tags: Vec::new(),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Product {
    pub id: i64,
    pub name: String,
    pub category: String,
    pub price: f64,
    #[serde(rename = "_geo", default, skip_serializing_if = "Option::is_none")]
    pub geo: Option<Geo>,
    #[serde(rename = "_geoDistance", default, skip_serializing)]
    pub distance: Option<f64>,
}

impl Meili for Product {
    const INDEX: &'static str = "products";
    const GEO: bool = true;
    const SEARCHABLE: &'static [&'static str] = &["name"];
    const FILTERABLE: &'static [&'static str] = &["category", "price"];
    const SORTABLE: &'static [&'static str] = &["price"];
}

pub fn product(id: i64, name: &str, category: &str, price: f64, lat: f64, lng: f64) -> Product {
    Product {
        id,
        name: name.to_owned(),
        category: category.to_owned(),
        price,
        geo: Some(Geo { lat, lng }),
        distance: None,
    }
}

pub async fn seed_products() {
    let task = Product::insert([
        product(1, "Red Widget", "tools", 10.0, 41.38, 2.17),
        product(2, "Blue Widget", "tools", 20.0, 41.40, 2.16),
        product(3, "Green Gadget", "toys", 30.0, 48.85, 2.35),
    ])
    .await
    .expect("insert")
    .expect("a task");

    Product::wait_for_task(&task, 20_000).await.expect("wait");
}

/// An index of `pk` as its primary key, as the PHP `Chunk` fixture has.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chunk {
    pub chunk_id: String,
    pub law_id: Option<String>,
    pub text: String,
}

impl Meili for Chunk {
    const INDEX: &'static str = "chunks";
    const PRIMARY_KEY: &'static str = "chunk_id";
    const SEARCHABLE: &'static [&'static str] = &["text"];
    const FILTERABLE: &'static [&'static str] = &["law_id"];
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Law {
    pub external_id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GlobalDoc {
    pub id: i64,
}

impl Meili for GlobalDoc {
    const INDEX: &'static str = "globals";
    const PREFIXED: bool = false;
}

/// A model with an embedder, to push `embedders` settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Passage {
    pub id: i64,
    pub text: String,
    #[serde(rename = "_vectors", default, skip_serializing_if = "Option::is_none")]
    pub vectors: Option<Value>,
}

impl Meili for Passage {
    const INDEX: &'static str = "passages";
    const SEARCHABLE: &'static [&'static str] = &["text"];

    fn embedders() -> Value {
        json!({ "default": { "source": "userProvided", "dimensions": 3 } })
    }
}

/// An application with its own index prefix, so tests in parallel never share an index.
pub fn configure() -> ApplicationBuilder {
    configure_with(
        LarameiliServiceProvider::new()
            .index::<Article>()
            .index::<Product>()
            .index::<Chunk>()
            .index::<Passage>(),
    )
}

pub fn configure_with(provider: LarameiliServiceProvider) -> ApplicationBuilder {
    let prefix = format!("lrt{}x{}_", std::process::id(), COUNTER.fetch_add(1, Ordering::SeqCst));

    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(move |providers| {
            providers.add(provider.clone());
        })
        .with_config(move |config, _| {
            let larameili = config.section_mut::<LarameiliConfig>();

            larameili.host = host();
            larameili.key = Some(key());
            larameili.prefix = prefix.clone();
        })
}

pub fn create() -> Application {
    configure().create()
}

/// Delete every index this test's application made, so the server is left as found.
pub async fn cleanup() {
    let prefix = laravel::config()
        .get::<LarameiliConfig>()
        .map(|config| config.prefix.clone())
        .unwrap_or_default();
    let client = Product::client();

    for index in client.get_indexes().await.expect("indexes") {
        let uid = index["uid"].as_str().unwrap_or_default();

        if !prefix.is_empty() && uid.starts_with(&prefix) {
            let task = client.delete_index(uid).await.expect("delete index");

            client.wait_for_task(task.uid, 10_000, 50).await.expect("index deleted");
        }
    }
}
