use std::future::Future;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::client::{Client, Index, Task};
use crate::config::settings;
use crate::error::{LarameiliError, Result};
use crate::query::MeiliQuery;
use crate::relations::BelongsToEloquent;

/// An Eloquent-style Meilisearch document: a typed struct that maps to one index.
///
/// The PHP package's `Meili` base class declares the index in `protected static` properties. Here
/// the struct is the document and the trait's constants are those properties, with the same names in
/// `SCREAMING_CASE`. Only `INDEX` is required.
///
/// ```ignore
/// use larameili::Meili;
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Debug, Clone, Serialize, Deserialize)]
/// pub struct Article {
///     pub id: String,
///     pub title: String,
///     pub status: String,
///     pub author_id: i64,
/// }
///
/// impl Meili for Article {
///     const INDEX: &'static str = "articles";
///     const SEARCHABLE: &'static [&'static str] = &["title", "body"];
///     const FILTERABLE: &'static [&'static str] = &["status", "author_id"];
///     const SORTABLE: &'static [&'static str] = &["published_at"];
/// }
///
/// let mut article = Article::find("abc").await?.unwrap();
/// article.title = "New title".to_owned();
/// article.save().await?;
///
/// let hits = Article::query()
///     .where_("status", "published")
///     .where_in("author_id", [1, 2, 3])
///     .order_by("published_at", "desc")
///     .limit(20)
///     .search("meilisearch")
///     .await?;
/// ```
///
/// A document's attributes are the struct's fields, so `article.title` replaces PHP's
/// `$article->title`. Fields the struct does not declare are dropped when a document is read, and
/// are not written back by `save()`. Declare the fields a partial read (`retrieve`) leaves out as
/// `Option`, or give them `#[serde(default)]`.
///
/// Writes to Meilisearch are asynchronous: every call returns a [`Task`] and the engine processes it
/// in the background. Use `save_and_wait()`, [`Task::wait`] or [`Meili::wait_for_task`] when the
/// change must be searchable immediately (importers, tests).
pub trait Meili: Serialize + DeserializeOwned + Send + Sync + Sized + 'static {
    /// The bare index name. The configured prefix is prepended unless `PREFIXED` is false.
    const INDEX: &'static str;

    /// The primary key attribute.
    const PRIMARY_KEY: &'static str = "id";

    /// Whether the configured prefix is prepended to the index name.
    const PREFIXED: bool = true;

    /// Whether documents carry a `_geo` field. Adds `_geo` to filterable and sortable on sync.
    const GEO: bool = false;

    /// `searchableAttributes`.
    const SEARCHABLE: &'static [&'static str] = &[];

    /// `filterableAttributes`.
    const FILTERABLE: &'static [&'static str] = &[];

    /// `sortableAttributes`.
    const SORTABLE: &'static [&'static str] = &[];

    /// `rankingRules`.
    const RANKING: &'static [&'static str] = &[];

    /// `stopWords`.
    const STOP_WORDS: &'static [&'static str] = &[];

    /// `synonyms`, as `(word, [synonyms])` pairs: `&[("js", &["javascript"])]`.
    const SYNONYMS: &'static [(&'static str, &'static [&'static str])] = &[];

    /// `distinctAttribute`.
    const DISTINCT: Option<&'static str> = None;

    /// `embedders`, a JSON object keyed by embedder name. `Value::Null` declares none. A function
    /// because a constant cannot hold JSON.
    fn embedders() -> Value {
        Value::Null
    }

    // ------------------------------------------------------------------
    // Query entrypoints
    // ------------------------------------------------------------------

    /// Start a fluent query on the index.
    fn query() -> MeiliQuery<Self> {
        MeiliQuery::new()
    }

    /// Fetch a single document by primary key, or `None` if it does not exist.
    ///
    /// Only a genuinely missing document is `None`: a missing index, a bad key or an unreachable host
    /// are errors.
    fn find(id: impl ToString) -> impl Future<Output = Result<Option<Self>>> + Send {
        let id = id.to_string();

        async move {
            match Self::index().get_document(&id).await {
                Ok(document) => Ok(Some(serde_json::from_value(document)?)),
                Err(error) if error.is_document_not_found() => Ok(None),
                Err(error) => Err(error),
            }
        }
    }

    /// List the first `limit` documents, without searching.
    fn all(limit: u32) -> impl Future<Output = Result<Vec<Self>>> + Send {
        Self::all_from(limit, 0)
    }

    /// List `limit` documents starting at `offset`, without searching.
    fn all_from(limit: u32, offset: u32) -> impl Future<Output = Result<Vec<Self>>> + Send {
        async move { Self::hydrate(Self::index().get_documents(limit, offset).await?) }
    }

    /// Search the index with just the query text.
    fn search(query: &str) -> impl Future<Output = Result<Vec<Self>>> + Send {
        Self::search_with(query, json!({}))
    }

    /// Raw search passthrough. `options` is forwarded to the engine as is: `filter`, `sort`,
    /// `limit`, `offset`, `hybrid`, `facets`... For most cases the fluent `query()` is nicer.
    fn search_with(query: &str, options: Value) -> impl Future<Output = Result<Vec<Self>>> + Send {
        let query = query.to_owned();

        async move {
            let result = Self::index().search(&query, options).await?;

            Self::hydrate(result.get_hits())
        }
    }

    /// Create and persist a document in one call. `attributes` is anything that serializes to the
    /// document: the struct, or a `json!` object as in PHP's array.
    ///
    /// The document is checked against the struct before it is written, so a missing required field
    /// is an error and nothing is sent.
    fn create(attributes: impl Serialize) -> impl Future<Output = Result<Self>> + Send {
        let document = serde_json::to_value(attributes).map_err(LarameiliError::from);

        async move {
            let instance: Self = serde_json::from_value(document?)?;

            instance.save().await?;

            Ok(instance)
        }
    }

    // ------------------------------------------------------------------
    // Instance persistence
    // ------------------------------------------------------------------

    /// The primary key value of this document.
    fn get_key(&self) -> Option<Value> {
        serde_json::to_value(self)
            .ok()
            .and_then(|document| document.get(Self::PRIMARY_KEY).cloned())
            .filter(|key| !key.is_null())
    }

    /// Set this document's geo point (lat/lng) for geosearch. The struct needs a `_geo` field, such as
    /// `#[serde(rename = "_geo")] pub geo: Option<Geo>`.
    ///
    /// # Errors
    ///
    /// Fails when the struct does not take the `_geo` field.
    fn set_geo(&mut self, lat: f64, lng: f64) -> Result<&mut Self> {
        let mut document = serde_json::to_value(&*self)?;

        document["_geo"] = json!({ "lat": lat, "lng": lng });

        *self = serde_json::from_value(document)?;

        Ok(self)
    }

    /// Insert or update this document. Returns the task, which [`Task::wait`] waits for.
    fn save(&self) -> impl Future<Output = Result<Task>> + Send {
        let document = serde_json::to_value(self).map_err(LarameiliError::from);

        async move { Self::index().add_documents(vec![document?], Self::PRIMARY_KEY).await }
    }

    /// Insert or update this document and block until it is indexed, `save(wait: true)` in PHP.
    fn save_and_wait(&self) -> impl Future<Output = Result<Task>> + Send {
        let saved = self.save();

        async move { Self::wait_for_task(&saved.await?, 5000).await }
    }

    /// Delete this document. `None` when it has no primary key, which PHP answers with `false`.
    fn delete(&self) -> impl Future<Output = Result<Option<Task>>> + Send {
        let id = self.get_key().and_then(|key| key_string(&key));

        async move {
            match id {
                Some(id) => Ok(Some(Self::index().delete_document(&id).await?)),
                None => Ok(None),
            }
        }
    }

    /// Delete this document and block until it is applied, `delete(wait: true)` in PHP.
    fn delete_and_wait(&self) -> impl Future<Output = Result<Option<Task>>> + Send {
        let deleted = self.delete();

        async move {
            match deleted.await? {
                Some(task) => Ok(Some(Self::wait_for_task(&task, 5000).await?)),
                None => Ok(None),
            }
        }
    }

    // ------------------------------------------------------------------
    // Bulk operations (each returns the Meilisearch task, or None on a no-op)
    // ------------------------------------------------------------------

    /// Insert or update many documents at once. For large sets prefer [`Meili::import`], which
    /// batches.
    fn insert<T: Serialize>(
        documents: impl IntoIterator<Item = T>,
    ) -> impl Future<Output = Result<Option<Task>>> + Send {
        let documents = normalize(documents);

        async move {
            let documents = documents?;

            if documents.is_empty() {
                return Ok(None);
            }

            Ok(Some(Self::index().add_documents(documents, Self::PRIMARY_KEY).await?))
        }
    }

    /// Update a single document, as `update_many` does for many: only the given fields change. The row
    /// must carry the primary key.
    fn update(attributes: impl Serialize) -> impl Future<Output = Result<Option<Task>>> + Send {
        Self::update_many([attributes])
    }

    /// Partially update many documents: only the given fields change and the rest of each stored
    /// document is preserved. Each row must carry the primary key.
    fn update_many<T: Serialize>(
        documents: impl IntoIterator<Item = T>,
    ) -> impl Future<Output = Result<Option<Task>>> + Send {
        let documents = normalize(documents);

        async move {
            let documents = documents?;

            if documents.is_empty() {
                return Ok(None);
            }

            Ok(Some(
                Self::index().update_documents(documents, Self::PRIMARY_KEY).await?,
            ))
        }
    }

    /// Delete documents by primary key.
    fn destroy<T: Into<Value>>(ids: impl IntoIterator<Item = T>) -> impl Future<Output = Result<Option<Task>>> + Send {
        let ids: Vec<Value> = ids.into_iter().map(Into::into).collect();

        async move {
            if ids.is_empty() {
                return Ok(None);
            }

            Ok(Some(Self::index().delete_documents(ids).await?))
        }
    }

    /// Delete every document matching a Meilisearch filter expression. The fields used must be part
    /// of `FILTERABLE`.
    fn delete_where(filter: &str) -> impl Future<Output = Result<Task>> + Send {
        let filter = filter.to_owned();

        async move { Self::index().delete_documents_by_filter(&filter).await }
    }

    /// Delete all documents in the index. The index itself stays.
    fn truncate() -> impl Future<Output = Result<Task>> + Send {
        async move { Self::index().delete_all_documents().await }
    }

    /// Stream documents into the index in batches of 1000, waiting for each one so a long import
    /// cannot outrun the engine. Returns the number of documents indexed.
    ///
    /// # Errors
    ///
    /// Fails with [`LarameiliError::TaskFailed`] when Meilisearch rejects a batch, for instance a
    /// document whose id has characters it does not accept. The message carries the error code and
    /// message of the task. PHP returns the count anyway.
    fn import<T: Serialize>(documents: impl IntoIterator<Item = T>) -> impl Future<Output = Result<usize>> + Send {
        Self::import_in_batches(documents, 1000, true)
    }

    /// [`Meili::import`] with your own batch size, and the choice of waiting for each batch.
    ///
    /// With `wait` the batches are checked as they finish and a failed one is an error. Without it
    /// nothing is checked: the number returned is what was SENT, not what was indexed, because
    /// Meilisearch processes the batches later and can still refuse them. Use [`Meili::insert`] to get
    /// the tasks, then [`Task::wait`](crate::Task::wait) and [`Task::failed`](crate::Task::failed).
    fn import_in_batches<T: Serialize>(
        documents: impl IntoIterator<Item = T>,
        batch_size: usize,
        wait: bool,
    ) -> impl Future<Output = Result<usize>> + Send {
        let documents = normalize(documents);

        async move {
            let documents = documents?;
            let mut imported = 0;

            for batch in documents.chunks(batch_size.max(1)) {
                let task = Self::index().add_documents(batch.to_vec(), Self::PRIMARY_KEY).await?;

                if wait {
                    let task = Self::wait_for_task(&task, 120_000).await?;

                    if task.failed() {
                        return Err(LarameiliError::TaskFailed(Box::new(task)));
                    }
                }

                imported += batch.len();
            }

            Ok(imported)
        }
    }

    // ------------------------------------------------------------------
    // Tasks
    // ------------------------------------------------------------------

    /// Block until a Meilisearch task finishes, polling every 50 ms. Returns the resolved task, which
    /// may have failed: check [`Task::failed`].
    fn wait_for_task(task: &Task, timeout_ms: u64) -> impl Future<Output = Result<Task>> + Send {
        let uid = task.uid;

        async move { Self::client().wait_for_task(uid, timeout_ms, 50).await }
    }

    // ------------------------------------------------------------------
    // Index & settings
    // ------------------------------------------------------------------

    /// The fully qualified index name, with the configured prefix when enabled.
    fn index_name() -> String {
        let prefix = if Self::PREFIXED {
            settings().prefix
        } else {
            String::new()
        };

        format!("{prefix}{}", Self::INDEX)
    }

    /// The Meilisearch index handle.
    fn index() -> Index {
        Self::client().index(Self::index_name())
    }

    /// The Meilisearch client.
    fn client() -> Client {
        Client::from_config()
    }

    /// The declared settings as a Meilisearch settings object. Settings left empty are left out, so
    /// syncing does not reset what the engine already has.
    fn settings() -> Value {
        let mut filterable: Vec<&str> = Self::FILTERABLE.to_vec();
        let mut sortable: Vec<&str> = Self::SORTABLE.to_vec();

        if Self::GEO {
            if !filterable.contains(&"_geo") {
                filterable.push("_geo");
            }

            if !sortable.contains(&"_geo") {
                sortable.push("_geo");
            }
        }

        let mut settings = Map::new();
        let mut put = |key: &str, list: &[&str]| {
            if !list.is_empty() {
                settings.insert(key.to_owned(), json!(list));
            }
        };

        put("searchableAttributes", Self::SEARCHABLE);
        put("filterableAttributes", &filterable);
        put("sortableAttributes", &sortable);
        put("rankingRules", Self::RANKING);
        put("stopWords", Self::STOP_WORDS);

        if !Self::SYNONYMS.is_empty() {
            let synonyms: Map<String, Value> = Self::SYNONYMS
                .iter()
                .map(|(word, synonyms)| ((*word).to_owned(), json!(synonyms)))
                .collect();

            settings.insert("synonyms".to_owned(), Value::Object(synonyms));
        }

        if let Some(distinct) = Self::DISTINCT {
            settings.insert("distinctAttribute".to_owned(), json!(distinct));
        }

        match Self::embedders() {
            Value::Null => {}
            Value::Object(embedders) if embedders.is_empty() => {}
            embedders => {
                settings.insert("embedders".to_owned(), embedders);
            }
        }

        Value::Object(settings)
    }

    /// Ensure the index exists and push the declared settings to the engine.
    fn sync() -> impl Future<Output = Result<()>> + Send {
        async move {
            Self::ensure_index().await?;

            let settings = Self::settings();

            if settings.as_object().is_some_and(|settings| !settings.is_empty()) {
                let task = Self::index().update_settings(settings).await?;
                let task = Self::wait_for_task(&task, 30_000).await?;

                if task.failed() {
                    return Err(LarameiliError::TaskFailed(Box::new(task)));
                }
            }

            Ok(())
        }
    }

    /// Create the index if it does not exist yet, waiting until it is ready. Any other failure, such
    /// as an unreachable host, is raised instead of being taken for a missing index.
    fn ensure_index() -> impl Future<Output = Result<()>> + Send {
        async move {
            let name = Self::index_name();

            match Self::client().get_index(&name).await {
                Ok(_) => return Ok(()),
                Err(error) if error.is_index_not_found() => {}
                Err(error) => return Err(error),
            }

            let task = Self::client()
                .create_index(&name, json!({ "primaryKey": Self::PRIMARY_KEY }))
                .await?;
            let task = Self::wait_for_task(&task, 30_000).await?;

            // Another process creating the index first counts as created.
            let raced = task
                .error
                .as_ref()
                .is_some_and(|error| error["code"] == "index_already_exists");

            if task.failed() && !raced {
                return Err(LarameiliError::TaskFailed(Box::new(task)));
            }

            Ok(())
        }
    }

    // ------------------------------------------------------------------
    // Relations
    // ------------------------------------------------------------------

    /// Define a link from this document to a model that lives elsewhere, typically an Eloquent-style
    /// model in the database. The document's `foreign_key` is matched against the related model's
    /// `owner_key`. `loader` fetches the related rows for a batch of keys.
    ///
    /// ```ignore
    /// impl Chunk {
    ///     pub fn law() -> BelongsToEloquent<Chunk, Law> {
    ///         Chunk::belongs_to_eloquent("law_id", "external_id", |keys| async move {
    ///             Ok(Law::query().filter(Law::external_id.is_in(keys)).get().await?)
    ///         })
    ///     }
    /// }
    /// ```
    fn belongs_to_eloquent<R, F, Fut>(foreign_key: &str, owner_key: &str, loader: F) -> BelongsToEloquent<Self, R>
    where
        R: Serialize + Clone + Send + 'static,
        F: Fn(Vec<Value>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<Vec<R>>> + Send + 'static,
    {
        BelongsToEloquent::new(foreign_key, owner_key, loader)
    }

    // ------------------------------------------------------------------
    // Serialization / hydration
    // ------------------------------------------------------------------

    /// The document as a JSON object.
    fn to_array(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// The document as a JSON string.
    fn to_json(&self) -> String {
        self.to_array().to_string()
    }

    /// Build instances from raw documents.
    ///
    /// # Errors
    ///
    /// Fails when a document does not fit the struct.
    fn hydrate(documents: impl IntoIterator<Item = Value>) -> Result<Vec<Self>> {
        documents
            .into_iter()
            .map(|document| serde_json::from_value(document).map_err(LarameiliError::from))
            .collect()
    }

    /// The primary key attribute name.
    fn primary_key_name() -> &'static str {
        Self::PRIMARY_KEY
    }
}

/// The documents of a bulk call as JSON.
fn normalize<T: Serialize>(documents: impl IntoIterator<Item = T>) -> Result<Vec<Value>> {
    documents
        .into_iter()
        .map(|document| serde_json::to_value(document).map_err(LarameiliError::from))
        .collect()
}

/// A primary key as the text of a URL.
pub(crate) fn key_string(key: &Value) -> Option<String> {
    match key {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

/// A point on the map, the shape of the `_geo` field. Give a document `#[serde(rename = "_geo")]
/// pub geo: Option<Geo>`, and the `_geoDistance` Meilisearch adds to the hits of a geo search is
/// `#[serde(rename = "_geoDistance", default, skip_serializing)] pub distance: Option<f64>`.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, Serialize)]
pub struct Geo {
    /// The latitude.
    pub lat: f64,
    /// The longitude.
    pub lng: f64,
}
