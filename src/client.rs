use std::time::Duration;

use laravel::http::client::{self, PendingRequest, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::config::settings;
use crate::error::{LarameiliError, Result};

/// A Meilisearch task: what every write returns, and what [`Client::wait_for_task`] resolves.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    /// The task's number, `taskUid` in the answer to a write and `uid` once it is fetched.
    #[serde(alias = "taskUid")]
    pub uid: u64,
    /// The index the task works on, when it works on one.
    #[serde(default)]
    pub index_uid: Option<String>,
    /// `enqueued`, `processing`, `succeeded`, `failed` or `canceled`.
    pub status: String,
    /// What the task does, such as `documentAdditionOrUpdate`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Why the task failed.
    #[serde(default)]
    pub error: Option<Value>,
    /// What the task did.
    #[serde(default)]
    pub details: Option<Value>,
}

impl Task {
    /// Whether Meilisearch has finished with the task, successfully or not.
    pub fn is_finished(&self) -> bool {
        matches!(self.status.as_str(), "succeeded" | "failed" | "canceled")
    }

    /// Whether the task succeeded.
    pub fn succeeded(&self) -> bool {
        self.status == "succeeded"
    }

    /// Whether the task failed or was canceled.
    pub fn failed(&self) -> bool {
        matches!(self.status.as_str(), "failed" | "canceled")
    }

    /// Block until the task finishes, for up to 5 seconds. Returns the finished task, which may have
    /// failed: check [`Task::failed`].
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch cannot be reached or the task does not finish in time.
    pub async fn wait(&self) -> Result<Task> {
        Client::from_config().wait_for_task(self.uid, 5000, 50).await
    }

    /// Like [`Task::wait`], with your own timeout and polling interval, in milliseconds.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch cannot be reached or the task does not finish in time.
    pub async fn wait_for(&self, timeout_ms: u64, interval_ms: u64) -> Result<Task> {
        Client::from_config()
            .wait_for_task(self.uid, timeout_ms, interval_ms)
            .await
    }
}

/// The Meilisearch HTTP client, `Meilisearch\Client` in the PHP package. It is built from the
/// `larameili` configuration each time, so there is nothing to reset between tests.
#[derive(Debug, Clone)]
pub struct Client {
    host: String,
    key: Option<String>,
}

impl Client {
    /// A client for a host and a key.
    pub fn new(host: impl Into<String>, key: Option<String>) -> Self {
        Self {
            host: host.into().trim_end_matches('/').to_owned(),
            key: key.filter(|key| !key.is_empty()),
        }
    }

    /// The client of the application's `larameili` configuration.
    pub fn from_config() -> Self {
        let config = settings();

        Self::new(config.host, config.key)
    }

    /// A handle on an index, which needs not exist yet.
    pub fn index(&self, uid: impl Into<String>) -> Index {
        Index {
            client: self.clone(),
            uid: uid.into(),
        }
    }

    /// The index's details.
    ///
    /// # Errors
    ///
    /// Fails with `index_not_found` when the index does not exist.
    pub async fn get_index(&self, uid: &str) -> Result<Value> {
        self.fetch(self.build("GET", &format!("/indexes/{}", encode(uid))))
            .await
    }

    /// Every index the key can see.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch cannot be reached or refuses the key.
    pub async fn get_indexes(&self) -> Result<Vec<Value>> {
        let page = self
            .fetch(self.build("GET", "/indexes").query([("limit", 1000)]))
            .await?;

        Ok(page["results"].as_array().cloned().unwrap_or_default())
    }

    /// Create an index. `options` may hold its `primaryKey`.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch cannot be reached or refuses the request.
    pub async fn create_index(&self, uid: &str, options: Value) -> Result<Task> {
        let mut body = Map::new();

        body.insert("uid".into(), json!(uid));

        if let Value::Object(options) = options {
            body.extend(options);
        }

        self.task(self.build("POST", "/indexes").json(Value::Object(body)))
            .await
    }

    /// Delete an index and its documents.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch cannot be reached or refuses the request.
    pub async fn delete_index(&self, uid: &str) -> Result<Task> {
        self.task(self.build("DELETE", &format!("/indexes/{}", encode(uid))))
            .await
    }

    /// A task by its number.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch cannot be reached or does not know the task.
    pub async fn get_task(&self, uid: u64) -> Result<Task> {
        let value = self.fetch(self.build("GET", &format!("/tasks/{uid}"))).await?;

        Ok(serde_json::from_value(value)?)
    }

    /// Poll a task until it finishes. A task that finished with an error is returned, not raised.
    ///
    /// # Errors
    ///
    /// Fails with [`LarameiliError::Timeout`] when the task is still running after `timeout_ms`.
    pub async fn wait_for_task(&self, uid: u64, timeout_ms: u64, interval_ms: u64) -> Result<Task> {
        let started = std::time::Instant::now();

        loop {
            let task = self.get_task(uid).await?;

            if task.is_finished() {
                return Ok(task);
            }

            if started.elapsed() >= Duration::from_millis(timeout_ms) {
                return Err(LarameiliError::Timeout {
                    task: uid,
                    waited_ms: timeout_ms,
                });
            }

            tokio::time::sleep(Duration::from_millis(interval_ms.max(1))).await;
        }
    }

    pub(crate) fn build(&self, method: &str, path: &str) -> PendingRequest {
        let url = format!("{}{path}", self.host);
        let request = match method {
            "POST" => client::post(url),
            "PUT" => client::put(url),
            "PATCH" => client::patch(url),
            "DELETE" => client::delete(url),
            _ => client::get(url),
        };

        match &self.key {
            Some(key) => request.token(key),
            None => request,
        }
    }

    /// Send a request and turn a Meilisearch error into a [`LarameiliError::Api`].
    pub(crate) async fn send(&self, request: PendingRequest) -> Result<Response> {
        let response = request.send().await?;

        if response.successful() {
            return Ok(response);
        }

        let body: Value = response.json().unwrap_or(Value::Null);
        let text = |key: &str| body[key].as_str().unwrap_or_default().to_owned();

        Err(LarameiliError::Api {
            status: response.status().as_u16(),
            code: text("code"),
            kind: text("type"),
            message: match body["message"].as_str() {
                Some(message) => message.to_owned(),
                None => response.text().chars().take(300).collect(),
            },
            link: text("link"),
        })
    }

    pub(crate) async fn fetch(&self, request: PendingRequest) -> Result<Value> {
        let response = self.send(request).await?;

        Ok(response.json()?)
    }

    pub(crate) async fn task(&self, request: PendingRequest) -> Result<Task> {
        let value = self.fetch(request).await?;

        Ok(serde_json::from_value(value)?)
    }
}

/// A handle on one index, `Meilisearch\Endpoints\Indexes` in the PHP package.
#[derive(Debug, Clone)]
pub struct Index {
    client: Client,
    uid: String,
}

impl Index {
    /// The index's name.
    pub fn uid(&self) -> &str {
        &self.uid
    }

    fn path(&self, rest: &str) -> String {
        format!("/indexes/{}{rest}", encode(&self.uid))
    }

    /// A document by its primary key.
    ///
    /// # Errors
    ///
    /// Fails with `document_not_found` when there is no such document, and with `index_not_found`
    /// when there is no such index.
    pub async fn get_document(&self, id: &str) -> Result<Value> {
        let path = self.path(&format!("/documents/{}", encode(id)));

        self.client.fetch(self.client.build("GET", &path)).await
    }

    /// A page of documents, without searching.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch cannot be reached or the index does not exist.
    pub async fn get_documents(&self, limit: u32, offset: u32) -> Result<Vec<Value>> {
        let request = self
            .client
            .build("GET", &self.path("/documents"))
            .query([("limit", limit), ("offset", offset)]);
        let page = self.client.fetch(request).await?;

        Ok(page["results"].as_array().cloned().unwrap_or_default())
    }

    /// Search the index. `options` are Meilisearch's search parameters, as `MeiliQuery::compile`
    /// builds them.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch cannot be reached or rejects the parameters.
    pub async fn search(&self, query: &str, options: Value) -> Result<SearchResult> {
        let mut body = match options {
            Value::Object(options) => options,
            _ => Map::new(),
        };

        body.insert("q".into(), json!(query));

        let request = self
            .client
            .build("POST", &self.path("/search"))
            .json(Value::Object(body));

        Ok(SearchResult(self.client.fetch(request).await?))
    }

    /// Add documents, replacing the ones with the same primary key.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch cannot be reached or rejects the request.
    pub async fn add_documents(&self, documents: Vec<Value>, primary_key: &str) -> Result<Task> {
        let request = self
            .client
            .build("POST", &self.path("/documents"))
            .query([("primaryKey", primary_key)])
            .json(documents);

        self.client.task(request).await
    }

    /// Update documents: only the fields given change.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch cannot be reached or rejects the request.
    pub async fn update_documents(&self, documents: Vec<Value>, primary_key: &str) -> Result<Task> {
        let request = self
            .client
            .build("PUT", &self.path("/documents"))
            .query([("primaryKey", primary_key)])
            .json(documents);

        self.client.task(request).await
    }

    /// Delete one document by its primary key.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch cannot be reached or rejects the request.
    pub async fn delete_document(&self, id: &str) -> Result<Task> {
        let path = self.path(&format!("/documents/{}", encode(id)));

        self.client.task(self.client.build("DELETE", &path)).await
    }

    /// Delete documents by primary key.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch cannot be reached or rejects the request.
    pub async fn delete_documents(&self, ids: Vec<Value>) -> Result<Task> {
        let request = self
            .client
            .build("POST", &self.path("/documents/delete-batch"))
            .json(ids);

        self.client.task(request).await
    }

    /// Delete the documents matching a filter. The fields it uses must be filterable.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch cannot be reached or rejects the filter.
    pub async fn delete_documents_by_filter(&self, filter: &str) -> Result<Task> {
        let request = self
            .client
            .build("POST", &self.path("/documents/delete"))
            .json(json!({ "filter": filter }));

        self.client.task(request).await
    }

    /// Delete every document, keeping the index.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch cannot be reached or rejects the request.
    pub async fn delete_all_documents(&self) -> Result<Task> {
        self.client
            .task(self.client.build("DELETE", &self.path("/documents")))
            .await
    }

    /// The index's settings.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch cannot be reached or the index does not exist.
    pub async fn get_settings(&self) -> Result<Value> {
        self.client
            .fetch(self.client.build("GET", &self.path("/settings")))
            .await
    }

    /// Change the index's settings. Only the keys given change.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch cannot be reached or rejects the settings.
    pub async fn update_settings(&self, settings: Value) -> Result<Task> {
        let request = self.client.build("PATCH", &self.path("/settings")).json(settings);

        self.client.task(request).await
    }
}

/// What a search returned, `Meilisearch\Search\SearchResult` in the PHP package.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchResult(Value);

impl SearchResult {
    /// The hits, as the documents Meilisearch returned.
    pub fn get_hits(&self) -> Vec<Value> {
        self.0["hits"].as_array().cloned().unwrap_or_default()
    }

    /// How many hits this answer holds.
    pub fn get_hits_count(&self) -> usize {
        self.0["hits"].as_array().map_or(0, Vec::len)
    }

    /// The facet distribution asked for with `facets()`: for each facet, how many hits have each
    /// value.
    pub fn get_facet_distribution(&self) -> Value {
        self.0.get("facetDistribution").cloned().unwrap_or_else(|| json!({}))
    }

    /// The estimated number of matches, which `limit` and `offset` searches answer with.
    pub fn get_estimated_total_hits(&self) -> Option<u64> {
        self.0["estimatedTotalHits"].as_u64()
    }

    /// The exact number of matches, which `page` and `hitsPerPage` searches answer with.
    pub fn get_total_hits(&self) -> Option<u64> {
        self.0["totalHits"].as_u64()
    }

    /// The number of pages, in a `page` search.
    pub fn get_total_pages(&self) -> Option<u64> {
        self.0["totalPages"].as_u64()
    }

    /// The milliseconds Meilisearch took.
    pub fn get_processing_time_ms(&self) -> Option<u64> {
        self.0["processingTimeMs"].as_u64()
    }

    /// The answer as Meilisearch sent it.
    pub fn to_array(&self) -> &Value {
        &self.0
    }
}

/// Percent-encode a path segment.
fn encode(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());

    for byte in segment.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }

    out
}
