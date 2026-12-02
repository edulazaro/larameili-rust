use std::collections::HashMap;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;

use crate::error::{LarameiliError, Result};
use crate::meili::{Meili, key_string};

type Loader<R> = Arc<dyn Fn(Vec<Value>) -> Pin<Box<dyn Future<Output = laravel::Result<Vec<R>>> + Send>> + Send + Sync>;

/// A link from a Meilisearch document to a model that lives elsewhere, `BelongsToEloquent` in the
/// PHP package.
///
/// Meilisearch has no joins, so this is a resolver, not a join: a document holds a foreign key and
/// the loader looks the related rows up by it. The PHP package calls Eloquent itself. Laravel Rust 0.1
/// has no public way to query a model by a column name, so the loader is yours, and the relation
/// works with any source.
///
/// ```ignore
/// impl Chunk {
///     pub fn law() -> BelongsToEloquent<Chunk, Law> {
///         Chunk::belongs_to_eloquent("law_id", "external_id", |keys| async move {
///             Ok(Law::query().filter(Law::external_id.is_in(keys)).get().await?)
///         })
///     }
/// }
///
/// let law = Chunk::law().resolve(&chunk).await?;
/// let rows = Chunk::query().semantic(0.7).with(Chunk::law).search("data protection").await?;
/// ```
pub struct BelongsToEloquent<M, R> {
    foreign_key: String,
    owner_key: String,
    loader: Loader<R>,
    model: PhantomData<fn() -> M>,
}

impl<M, R> Clone for BelongsToEloquent<M, R> {
    fn clone(&self) -> Self {
        Self {
            foreign_key: self.foreign_key.clone(),
            owner_key: self.owner_key.clone(),
            loader: Arc::clone(&self.loader),
            model: PhantomData,
        }
    }
}

impl<M, R> std::fmt::Debug for BelongsToEloquent<M, R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BelongsToEloquent")
            .field("foreign_key", &self.foreign_key)
            .field("owner_key", &self.owner_key)
            .finish_non_exhaustive()
    }
}

impl<M, R> BelongsToEloquent<M, R> {
    /// The attribute of the document that holds the key.
    pub fn foreign_key(&self) -> &str {
        &self.foreign_key
    }

    /// The attribute of the related model the key is matched against.
    pub fn owner_key(&self) -> &str {
        &self.owner_key
    }
}

impl<M: Meili, R: Serialize + Clone + Send + 'static> BelongsToEloquent<M, R> {
    /// A relation. Prefer [`Meili::belongs_to_eloquent`].
    pub fn new<F, Fut>(foreign_key: &str, owner_key: &str, loader: F) -> Self
    where
        F: Fn(Vec<Value>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<Vec<R>>> + Send + 'static,
    {
        Self {
            foreign_key: foreign_key.to_owned(),
            owner_key: owner_key.to_owned(),
            loader: Arc::new(move |keys| Box::pin(loader(keys))),
            model: PhantomData,
        }
    }

    /// Resolve the related model of one document, or `None`.
    ///
    /// # Errors
    ///
    /// Fails when the loader does.
    pub async fn resolve(&self, parent: &M) -> Result<Option<R>> {
        Ok(self
            .load(std::slice::from_ref(parent))
            .await?
            .into_iter()
            .next()
            .flatten())
    }

    /// Resolve the related models of many documents with one call to the loader. The answer lines up
    /// with `parents`.
    ///
    /// # Errors
    ///
    /// Fails when the loader does.
    pub async fn load(&self, parents: &[M]) -> Result<Vec<Option<R>>> {
        let keys: Vec<Option<Value>> = parents
            .iter()
            .map(|parent| {
                serde_json::to_value(parent)
                    .ok()
                    .and_then(|document| document.get(&self.foreign_key).cloned())
                    .filter(|key| !key.is_null())
            })
            .collect();

        let mut wanted: Vec<Value> = Vec::new();

        for key in keys.iter().flatten() {
            if !wanted.contains(key) {
                wanted.push(key.clone());
            }
        }

        if wanted.is_empty() {
            return Ok(vec![None; parents.len()]);
        }

        let rows = (self.loader)(wanted).await.map_err(LarameiliError::Relation)?;
        let mut by_key: HashMap<String, R> = HashMap::new();

        for row in rows {
            let owner = serde_json::to_value(&row)?.get(&self.owner_key).and_then(key_string);

            if let Some(owner) = owner {
                by_key.entry(owner).or_insert(row);
            }
        }

        Ok(keys
            .iter()
            .map(|key| {
                key.as_ref()
                    .and_then(key_string)
                    .and_then(|key| by_key.get(&key).cloned())
            })
            .collect())
    }
}
