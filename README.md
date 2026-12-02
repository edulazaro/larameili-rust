![Larameili for Laravel Rust](art/banner.png)

# Larameili for Laravel Rust

<p align="center">
    <a href="https://github.com/edulazaro/larameili-rust/actions/workflows/tests.yml"><img src="https://github.com/edulazaro/larameili-rust/actions/workflows/tests.yml/badge.svg" alt="Tests"></a>
    <a href="https://crates.io/crates/larameili"><img src="https://img.shields.io/crates/v/larameili" alt="Crates.io"></a>
    <a href="https://crates.io/crates/larameili"><img src="https://img.shields.io/crates/d/larameili" alt="Downloads"></a>
    <a href="https://docs.rs/larameili"><img src="https://img.shields.io/docsrs/larameili" alt="Docs.rs"></a>
    <a href="https://github.com/edulazaro/larameili-rust/blob/main/LICENSE.md"><img src="https://img.shields.io/crates/l/larameili" alt="License"></a>
</p>

**Eloquent-style models for Meilisearch.** Treat a Meilisearch index as your database: find, search (keyword or hybrid), save and delete documents through a model, with the index settings declared in code.

Laravel Scout mirrors an Eloquent model into a search index. Larameili is for the other case: documents that live in Meilisearch as their primary store, with an Active Record API on top. The two do not overlap, and you can use both.

It is the port of [Larameili](https://github.com/edulazaro/larameili), the PHP package, to [Laravel Rust](https://laravel.com/rust). **It targets Laravel Rust 0.1, which is in beta, and its API follows the framework's changes until 1.0.** The names, the behaviour and this document follow the PHP package. Where Rust cannot say the same thing, the section says so, and the [differences](#differences-from-the-php-package) are collected at the end.

### When you want this

The case it was built for is chunked text searched semantically: legal articles, documentation, transcripts, support tickets, anything you split into passages and retrieve by meaning. Those chunks have no life of their own in your relational schema. Nothing joins them, nothing updates them one by one, and the only question you ever ask is "which passages are relevant to this query, within this filter".

Put them in Postgres and you own two copies of the same data plus the job of keeping them in step: a sync command, a queue worker, drift when a job fails, and a reindex script for when the embedder changes. None of that work makes the search better, because the answer still comes out of Meilisearch. Treating the index as the source of truth removes the second copy and everything written to maintain it. You keep your relational schema for the entities that deserve it, and the chunks point at them by foreign key ([Relations to database models](#relations-to-database-models)).

The trade is real and worth stating: no transactions, no joins, no constraints. For chunks that is not a loss. For orders and invoices it would be, so leave those in your database.

## Requirements

- Laravel Rust 0.1.
- A Meilisearch server. The core (documents, filtering, sorting, pagination, geo) works on Meilisearch 1.x. Hybrid search (`semantic()`) needs the version where the vector store is stable, **Meilisearch 1.13 or newer**: on 1.11 the server refuses `embedders` in the settings until you enable the experimental feature. The test suite runs against 1.59.

## Installation

```bash
cargo add larameili
```

Register the service provider in `src/app.rs`, with the models `meili:sync` should know about:

```rust
use larameili::LarameiliServiceProvider;
use laravel::prelude::*;

use crate::meili::{Article, Chunk};

pub fn configure() -> ApplicationBuilder {
    Application::configure().with_providers(|providers| {
        providers.add(
            LarameiliServiceProvider::new()
                .index::<Article>()
                .index::<Chunk>(),
        );
    })
}
```

The provider adds the configuration and the `meili:sync` and `make:meili` commands. The crate does not need Laravel Rust's `database` feature, so it works in an application without a database.

By default it reads the same `MEILISEARCH_HOST` and `MEILISEARCH_KEY` environment variables Laravel Scout uses, so an app that already talks to Meilisearch needs nothing else. To change the rest, set it in `src/app.rs`:

```rust
use larameili::LarameiliConfig;

Application::configure().with_config(|config, _| {
    config.section_mut::<LarameiliConfig>().prefix = "staging_".to_owned();
})
```

## Define a model

A model maps to one index. The document is a struct that derives `Serialize` and `Deserialize`, and the index is declared by implementing the `Meili` trait: its constants are the PHP class's `protected static` properties, with the same names. Only `INDEX` is required.

```rust
use larameili::Meili;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Article {
    pub id: String,
    pub title: String,
    pub status: String,
    pub author_id: i64,
}

impl Meili for Article {
    const INDEX: &'static str = "articles";

    const PRIMARY_KEY: &'static str = "id";

    const SEARCHABLE: &'static [&'static str] = &["title", "body"];
    const FILTERABLE: &'static [&'static str] = &["status", "author_id"];
    const SORTABLE: &'static [&'static str] = &["published_at"];
}
```

Generate one with the command, which fills the index name from the type and writes `src/meili/article.rs`:

```bash
cargo run -- make:meili Article
```

The attributes of a document are the fields of the struct, so `article.title` takes the place of PHP's `$article->title`, and the compiler checks it. A field the struct does not declare is dropped when a document is read and is not written back by `save()`. If you need to keep unknown fields, add `#[serde(flatten)] pub extra: serde_json::Map<String, serde_json::Value>`.

The other settings follow the same pattern:

| PHP | Rust |
| --- | --- |
| `$index` | `const INDEX` |
| `$primaryKey` | `const PRIMARY_KEY` |
| `$prefixed` | `const PREFIXED` |
| `$geo` | `const GEO` |
| `$searchable`, `$filterable`, `$sortable`, `$ranking`, `$stopWords` | `const SEARCHABLE`, `FILTERABLE`, `SORTABLE`, `RANKING`, `STOP_WORDS` |
| `$synonyms` | `const SYNONYMS`, as pairs: `&[("js", &["javascript"])]` |
| `$distinct` | `const DISTINCT: Option<&str>` |
| `$embedders` | `fn embedders() -> serde_json::Value`, because a constant cannot hold JSON |
| `$casts` | the field types, see [Casts](#casts) |

## Push the settings

The searchable, filterable, sortable, ranking, synonyms and embedders settings you declare live in code, not in the engine, until you sync them. List your models in the provider, as shown above, and run the command:

```bash
cargo run -- meili:sync            # create indexes + apply settings for all listed models
cargo run -- meili:sync Article    # just one
```

`meili:sync` creates the index if it does not exist and is safe to run repeatedly. It waits for each task, and fails if Meilisearch rejects the settings. A model is named by its type name, `Article`, or by its full path, `my_app::meili::Article`.

In code, `Article::sync().await?` does the same for one model.

## Read and write

It reads like Eloquent. Every call that talks to Meilisearch is `async`.

```rust
use crate::meili::Article;

let article = Article::find("abc").await?;      // by primary key, or None

let mut article = article.unwrap();
article.title = "New title".to_owned();
article.save().await?;                          // insert or update

Article::create(json!({ "id": "xyz", "title": "Hello", "status": "draft", "author_id": 1 })).await?;

article.delete().await?;

Article::all(50).await?;                        // browse without searching
Article::all_from(50, 100).await?;              // 50 documents, from the 100th
```

`find()` returns `None` only when the document genuinely does not exist. A missing index, a bad key or an unreachable host are errors (`Err(LarameiliError)`), not a `None`.

`create()` takes anything that serializes to the document: the struct, or a `json!` object as the PHP array. It is checked against the struct first, so a document that does not fit is an error and nothing is sent.

Writes to Meilisearch are asynchronous: every call returns a `Task` and the engine processes it in the background. See [Waiting for tasks](#waiting-for-tasks).

## Casts

Meilisearch returns raw JSON. The PHP package turns it back into types with a `$casts` map; here the field types do that as the document is deserialized: `i64`, `f64`, `bool`, `String`, `Vec<T>` and enums with serde's own derive cover the `int`, `float`, `bool`, `string`, `array` and backed enum casts.

The two casts that need more are in `larameili::casts`:

```rust
use larameili::casts;
use laravel::time::Timestamp;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Article {
    pub id: String,
    pub status: Status,                              // an enum, derive Serialize and Deserialize

    #[serde(with = "casts::datetime")]               // an RFC 3339 string or epoch seconds
    pub published_at: Timestamp,

    #[serde(default, with = "casts::datetime::option")]
    pub archived_at: Option<Timestamp>,

    #[serde(with = "casts::array")]                  // an array, or a string holding JSON
    pub tags: Vec<String>,
}
```

## Query

`query()` returns a fluent builder that compiles into Meilisearch parameters and hydrates the hits back into models.

```rust
let hits = Article::query()
    .where_("status", "published")
    .where_in("author_id", [1, 2, 3])
    .order_by("published_at", "desc")
    .limit(20)
    .search("meilisearch")
    .await?;
```

`where` is a keyword in Rust, so the method is `where_`. Filter helpers map to Meilisearch's filter syntax:

```rust
Article::query().where_op("year", ">", 2020).get().await?;        // year > 2020
Article::query().where_not("status", "draft").get().await?;
Article::query().where_raw("rating >= 4 OR featured = true").get().await?;
```

`get()` is `search("")` for a pure filter or browse, `first()` returns one model, and `raw()` gives you the untouched search result when you need facets or totals:

```rust
let result = Article::query().facets(["status"]).raw("laravel").await?;

result.get_facet_distribution();
result.get_estimated_total_hits();
```

Rust has no optional arguments, so where PHP's method takes an optional query, there are two: `first()` and `first_matching("text")`, and the same for `count`, `exists` and `paginate`. `Article::search("text")` is the raw passthrough, and `Article::search_with("text", json!({ "filter": "..." }))` forwards Meilisearch's options as they are.

## Hybrid search

This is the part worth reading. If the index has an embedder, `semantic()` turns the query into a hybrid one: Meilisearch runs the keyword search and the vector search together and fuses the rankings. The ratio is `0` for keyword-only, `1` for vector-only, and `0.5` for an even blend.

```rust
Article::query()
    .where_("status", "published")
    .semantic(0.5)                      // uses the configured embedder
    .search("how do I cancel a subscription")
    .await?;

Article::query().semantic_with(0.5, "openai").search("...").await?;   // a named embedder
```

Neither half is enough on its own. Keyword search misses "cancel a subscription" when the document says "terminate your plan". Vector search misses exact tokens, which is exactly what invoice numbers, article references, error codes and proper nouns are. Hybrid retrieves both, so a query that mixes a code and a paraphrase still lands.

The ratio is the knob. Lean towards `0.2` when your users type identifiers and exact phrases, towards `0.8` for natural-language questions, and start at `0.5` when you do not know yet. It is per query, so a search box and a RAG retriever can use the same index with different ratios.

### The whole retrieval step in one query

Filters, hybrid ranking and the hop back into your database compose, so what is usually a retrieval pipeline is one statement:

```rust
let rows = Chunk::query()
    .where_("territorial_scope", "es")     // hard filter, pre-search
    .where_op("year", ">=", 2020)
    .semantic(0.7)                         // ranked by meaning
    .limit(8)
    .with(Chunk::law)                      // one call to the loader for every hit
    .search(question)
    .await?;

for (chunk, law) in rows {
    chunk.text;                            // what you put in the prompt
    law.unwrap().title;                    // the citation, from your database
}
```

The filters are applied by the engine before ranking, so scoping to a tenant, a language or a date range costs nothing and cannot leak. `with()` batches every hit's foreign key into a single lookup, which is what keeps citations cheap: the passage comes from Meilisearch, the entity it belongs to comes from your database, and there is no N+1 in between.

Declare the embedder on the model in `embedders()` and run `meili:sync` to push it. Meilisearch generates and stores the vectors, so nothing in your application queues embedding jobs or holds an embedding client.

```rust
fn embedders() -> serde_json::Value {
    json!({ "default": { "source": "openAi", "model": "text-embedding-3-small", "documentTemplate": "{{doc.text}}" } })
}
```

## Pagination

`paginate()` returns a Laravel Rust `Paginator`, which serializes to JSON and renders its links like the paginator of the database. It reads the current page from the request, and uses Meilisearch's page mode, which reports an exact total.

```rust
let articles = Article::query()
    .where_("status", "published")
    .order_by("published_at", "desc")
    .paginate(15)
    .await?;

articles.total();         // exact
articles.items();         // the page
```

To give the page and a query text yourself, use `paginate_matching(15, Some(2), "text")`.

## Geo search

Set `const GEO: bool = true;` on the model and `meili:sync` adds `_geo` to the filterable and sortable attributes for you. The document carries the point in a `_geo` field, which `Geo` types, and `set_geo()` fills:

```rust
use larameili::Geo;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Place {
    pub id: i64,
    #[serde(rename = "_geo", default, skip_serializing_if = "Option::is_none")]
    pub geo: Option<Geo>,
    #[serde(rename = "_geoDistance", default, skip_serializing)]
    pub distance: Option<f64>,
}

place.set_geo(41.3874, 2.1686)?;
place.save().await?;
```

Then filter by radius or bounding box and sort by distance. Every hit carries a `_geoDistance` in meters when you sort or filter by geo, which the `distance` field above reads.

```rust
Place::query()
    .near(41.3874, 2.1686, 5000.0)             // within 5 km
    .order_by_distance(41.3874, 2.1686)        // nearest first
    .search("coffee")
    .await?;

Place::query()
    .within_box([41.45, 2.23], [41.32, 2.10])
    .get()
    .await?;
```

## Bulk operations

For importers and backfills, work in batches.

```rust
Article::insert(rows).await?;                   // add or replace many documents

Article::update_many([                          // partial update: only these fields change
    json!({ "id": "abc", "status": "archived" }),
]).await?;
Article::update(json!({ "id": "abc", "status": "archived" })).await?;   // one document

Article::destroy(["abc", "xyz"]).await?;        // delete by primary key
Article::delete_where(r#"status = "spam""#).await?;   // delete by filter (field must be filterable)
Article::truncate().await?;                     // empty the index

Article::import(documents).await?;              // batches of 1000, waiting for each
Article::import_in_batches(documents, 500, false).await?;
```

Each call returns the Meilisearch `Task`, or `None` when there was nothing to do. `import()` returns the number of documents indexed, and fails when Meilisearch rejects a batch: it waits for each batch and a task that finished as `failed` is a `LarameiliError::TaskFailed`, whose message carries the error code and the message of Meilisearch, such as ``Meilisearch task 271 (documentAdditionOrUpdate) failed [invalid_document_id]: Document identifier `"cómo-instalar-rust"` is invalid. ...``. A document id may only hold letters without accents, digits, hyphens and underscores, so `slug()` is not enough when the title has accents: use `ascii()` first.

`import_in_batches(documents, size, false)` does not wait, so nothing is checked: the number it returns is what was **sent**, not what was indexed, and Meilisearch can still refuse the batches afterwards. When you need to know, use `insert()`, which returns the `Task`, and then `task.wait()` and `task.failed()`.

## Waiting for tasks

Every write returns a `Task`. Wait for it when the change must be searchable immediately (importers, tests):

```rust
let task = article.save().await?;
task.wait().await?;                              // up to 5 seconds, then it fails
task.wait_for(30_000, 100).await?;               // your timeout and polling interval, in ms

article.save_and_wait().await?;                  // save(wait: true) in PHP
article.delete_and_wait().await?;

Article::wait_for_task(&task, 20_000).await?;
```

A task that finishes with an error is returned, not raised: check `task.failed()` and `task.error`. A task that does not finish in time is `LarameiliError::Timeout`.

## Relations to database models

Meilisearch has no joins, so relations are resolvers, not joins: a document holds a foreign key, and the relation looks the related model up by it. Declare one with `belongs_to_eloquent`, as an associated function on the model.

```rust
use larameili::BelongsToEloquent;

impl Chunk {
    pub fn law() -> BelongsToEloquent<Chunk, Law> {
        Chunk::belongs_to_eloquent("law_id", "external_id", |keys| async move {
            Ok(Law::query().filter(Law::external_id.is_in(keys)).get().await?)
        })
    }
}
```

The third argument is the loader: it receives the keys of the documents in hand and returns the related rows. It is the one thing that differs from PHP, where the package queries Eloquent itself (see [the differences](#differences-from-the-php-package)). The related type only needs to be `Serialize` and `Clone`, which a Laravel Rust model is.

Resolve it lazily for one document, the way PHP's `$chunk->law` does:

```rust
let law = Chunk::law().resolve(&chunk).await?;       // Option<Law>
```

Or eager-load with `with()` on the query, which batches every hit's lookup into one call to the loader and pairs each model with what it resolved to:

```rust
let rows = Chunk::query()
    .where_("territorial_scope", "es")
    .with(Chunk::law)                  // one loader call for every hit
    .search("data protection")
    .await?;

for (chunk, law) in &rows { /* ... */ }
```

`with()` takes one relation. For more, load them yourself with `Chunk::law().load(&chunks).await?`, which answers with one `Option` per document, in order.

## Errors

Everything returns `larameili::Result<T>`, whose error is a `LarameiliError`. It converts into Laravel Rust's error with `?`, so a handler can return `laravel::Result` and use it as is.

| Variant | Meaning |
| --- | --- |
| `Api { status, code, kind, message, link }` | Meilisearch refused the request. `error.error_code()` is the `errorCode` of the PHP client, such as `document_not_found` or `index_not_found`. |
| `Connection` | Meilisearch could not be reached, or timed out. |
| `Timeout { task, waited_ms }` | A task did not finish in time. |
| `TaskFailed` | `sync()` waited for a task that failed. |
| `Decode` | A document does not fit the struct, or a document to write is not an object. |
| `Misconfigured` | The package was misused (`LarameiliException` in PHP). |
| `Relation` | The loader of a relation failed. |

## Configuration

The keys and defaults are the PHP package's. Everything lives in `LarameiliConfig`.

| Key | Environment | Default |
| --- | --- | --- |
| `host` | `MEILISEARCH_HOST` | `http://localhost:7700` |
| `key` | `MEILISEARCH_KEY` | none |
| `prefix` | `MEILISEARCH_PREFIX` | empty, prepended to every model's index name |
| `embedder` | `MEILISEARCH_EMBEDDER` | `default`, used by `semantic()` without a name |

A model can opt out of the prefix with `const PREFIXED: bool = false;`. The PHP `indexes` key is the provider's `.index::<Model>()`.

## Testing

The tests of this crate run against a real Meilisearch, because the behaviour that matters is the server's: filters, sorting, facets, tasks. Start one and point the tests at it:

```bash
docker run -d --name meili -p 7700:7700 -e MEILI_MASTER_KEY=masterKey getmeili/meilisearch:v1.59.0

MEILISEARCH_HOST=http://localhost:7700 MEILISEARCH_KEY=masterKey cargo test
```

Each test application gets an index prefix of its own, so the tests run in parallel and clean up after themselves. The cases a real server cannot produce, an unreachable host and a task that never finishes, use `client::fake()`.

In your own application's tests, point `LarameiliConfig` at a Meilisearch of your own with a prefix per test, as `tests/common/mod.rs` here does. `client::fake()` works for the requests of this crate too, since they go through Laravel Rust's HTTP client.

## Differences from the PHP package

- **Models are typed.** The document is a struct and the index is the `Meili` trait implemented for it, with constants in place of `protected static` properties. Attributes are fields, not magic properties, so there is no `__get`, no `$model->missing` returning `null`, and a field the struct does not declare is not kept.
- **Casts are field types**, with `casts::datetime` and `casts::array` for the two that need more. `$casts` itself does not exist.
- **`import()` fails when Meilisearch rejects a batch.** PHP's `import()` waits for each batch but never looks at the finished task, so it returns the number of documents sent even when the index stayed empty. Here a batch that waits and fails is a `LarameiliError::TaskFailed` with the error code and message of the task, and the count only includes batches that succeeded. Without waiting (`wait = false`) the count is still what was sent.
- **`where` is `where_`, and there is no overloading.** PHP's three-argument `where('year', '>', 2000)` is `where_op("year", ">", 2000)`. The same goes for the methods with an optional argument: `first()`/`first_matching(q)`, `count()`/`count_matching(q)`, `exists()`/`exists_matching(q)`, `paginate(n)`/`paginate_matching(n, page, q)`, `semantic(r)`/`semantic_with(r, embedder)`, `search(q)`/`search_with(q, options)`, `all(limit)`/`all_from(limit, offset)`, `order_by_distance(...)`/`order_by_distance_in(..., direction)`, `import(docs)`/`import_in_batches(docs, size, wait)`.
- **`save(wait: true)` is `save_and_wait()`**, and `delete(wait: true)` is `delete_and_wait()`. Writes return the `Task`, where PHP returns `true`, so `task.wait()` is the other way to wait. `wait_for_task(&task, timeout_ms)` takes the polling interval from the client: use `Client::wait_for_task(uid, timeout_ms, interval_ms)` to set it.
- **`update()` exists here.** It updates one document with `update_many`'s semantics; PHP only has `updateMany`.
- **The query builder is by value.** Each method takes the builder and returns it, so `let q = Article::query(); q.where_(...)` needs `let q = q.where_(...)`. A chain reads the same.
- **`with('law')` is `with(Chunk::law)`, and it changes the result.** Rust cannot attach a relation to a typed struct after the fact, so a query with `with()` returns `(model, Option<related>)` pairs. It takes one relation.
- **The relation has a loader.** `belongsToEloquent(Law::class, ...)` queries Eloquent by itself. Laravel Rust 0.1 has no public way to query a model by a column name chosen at run time (its generic query is hidden), so `belongs_to_eloquent` takes the closure that does the lookup, and it works with any source, not only the database. The foreign key and owner key have no defaults: PHP derives `law_id` from the class name, and there is no class name to read here.
- **Models are registered in the provider**, not listed in `config('larameili.indexes')`: Rust has no class names to put in a config file. `LarameiliServiceProvider::new().index::<Article>()` is that list, and `meili:sync` finds a model by its type name.
- **`make:meili` writes `src/meili/<name>.rs`** and leaves you to declare the module and register it. PHP writes `app/Meili/<Name>.php` into the autoloaded namespace.
- **No static client to reset.** `Meili::client()` builds a client from the configuration on every call, so there is no `resetClient()`. The client uses Laravel Rust's HTTP client rather than meilisearch-php, which is what makes `client::fake()` work.
- **Errors are one enum**, `LarameiliError`, in place of `LarameiliException` and the Meilisearch client's exception classes. `ensure_index()` only treats `index_not_found` as a missing index: the PHP code catches any exception, so an unreachable host there turns into an attempt to create the index. `sync()` fails when the settings task fails; PHP does not look.
- **Filter values escape `\` as well as `"`.** The PHP quoting only escapes the quote, so a value with a backslash is read by Meilisearch as an escape sequence.
- **`null` in a filter is `null`.** PHP turns it into `""`.
- **`toArray()` is `to_array()`, `toJson()` is `to_json()`, `getKey()` is `get_key()`** and the rest of the names are snake case. `SearchResult` keeps the client's `get_hits()`, `get_facet_distribution()`, `get_estimated_total_hits()` and `get_total_hits()`.

## Sponsors

Larameili for Laravel Rust is supported by the following sponsors. Thank you for keeping it growing:

<p>
  <a href="https://kenodo.com"><img src="art/logo-kenodo.png" width="24" alt="Kenodo"></a>&nbsp;<a href="https://kenodo.com">Kenodo</a>&nbsp;&nbsp;&nbsp;&nbsp;
  <a href="https://andorradev.com"><img src="art/logo-andorradev.png" width="24" alt="AndorraDev"></a>&nbsp;<a href="https://andorradev.com">AndorraDev</a>
</p>

## Author

Created by [Edu Lazaro](https://edulazaro.com)

## License

Larameili for Laravel Rust is open-sourced software licensed under the [MIT license](LICENSE.md).
