use std::marker::PhantomData;

use laravel::pagination::{self, Paginator};
use serde_json::{Map, Value, json};

use crate::client::SearchResult;
use crate::error::Result;
use crate::meili::Meili;
use crate::relations::BelongsToEloquent;
use serde::Serialize;

/// Fluent query builder for a [`Meili`] model. It compiles `where_()`, `order_by()`... into
/// Meilisearch search parameters and hydrates the hits back into models.
///
/// ```ignore
/// Article::query()
///     .where_("status", "published")
///     .where_in("author_id", [1, 2, 3])
///     .order_by("published_at", "desc")
///     .semantic(0.5)
///     .limit(20)
///     .search("vector search")
///     .await?;
/// ```
///
/// Every method takes and returns the builder, so a chain reads like the PHP one. The methods that
/// take an optional query in PHP come in two forms: `first()` and `first_matching(query)`, and the
/// same for `count`, `exists` and `paginate`.
#[derive(Debug)]
pub struct MeiliQuery<M> {
    filters: Vec<String>,
    sort: Vec<String>,
    limit: Option<u32>,
    offset: Option<u32>,
    hybrid: Option<Value>,
    retrieve: Option<Vec<String>>,
    facets: Option<Vec<String>>,
    matching_strategy: Option<String>,
    model: PhantomData<fn() -> M>,
}

impl<M> Clone for MeiliQuery<M> {
    fn clone(&self) -> Self {
        Self {
            filters: self.filters.clone(),
            sort: self.sort.clone(),
            limit: self.limit,
            offset: self.offset,
            hybrid: self.hybrid.clone(),
            retrieve: self.retrieve.clone(),
            facets: self.facets.clone(),
            matching_strategy: self.matching_strategy.clone(),
            model: PhantomData,
        }
    }
}

impl<M: Meili> Default for MeiliQuery<M> {
    fn default() -> Self {
        Self::new()
    }
}

impl<M: Meili> MeiliQuery<M> {
    /// An empty query on the model's index. `M::query()` is the usual way in.
    pub fn new() -> Self {
        Self {
            filters: Vec::new(),
            sort: Vec::new(),
            limit: None,
            offset: None,
            hybrid: None,
            retrieve: None,
            facets: None,
            matching_strategy: None,
            model: PhantomData,
        }
    }

    /// Eager-load a relation declared on the model, as a function: `with(Chunk::law)`. The results
    /// then come as `(model, related)` pairs, with every hit's lookup batched into one call to the
    /// relation's loader.
    pub fn with<R, F>(self, relation: F) -> WithQuery<M, R>
    where
        F: Fn() -> BelongsToEloquent<M, R>,
        R: Serialize + Clone + Send + 'static,
    {
        WithQuery {
            query: self,
            relation: relation(),
        }
    }

    // ------------------------------------------------------------------
    // Filters
    // ------------------------------------------------------------------

    /// Add a filter: `where_("status", "published")` is `status = "published"`. Rust has no
    /// overloading and `where` is a keyword, so the PHP `where('year', '>', 2000)` is
    /// [`MeiliQuery::where_op`].
    #[must_use]
    pub fn where_(self, field: &str, value: impl Into<Value>) -> Self {
        self.where_op(field, "=", value)
    }

    /// Add a filter with an operator: `where_op("year", ">", 2000)` is `year > 2000`.
    #[must_use]
    pub fn where_op(mut self, field: &str, operator: &str, value: impl Into<Value>) -> Self {
        self.filters
            .push(format!("{field} {operator} {}", quote(&value.into())));

        self
    }

    /// `field IN [a, b, c]`.
    #[must_use]
    pub fn where_in<V: Into<Value>>(mut self, field: &str, values: impl IntoIterator<Item = V>) -> Self {
        let list: Vec<String> = values.into_iter().map(|value| quote(&value.into())).collect();

        self.filters.push(format!("{field} IN [{}]", list.join(", ")));

        self
    }

    /// `field != value`.
    #[must_use]
    pub fn where_not(mut self, field: &str, value: impl Into<Value>) -> Self {
        self.filters.push(format!("{field} != {}", quote(&value.into())));

        self
    }

    /// Add a raw Meilisearch filter expression, wrapped in parentheses.
    #[must_use]
    pub fn where_raw(mut self, expression: &str) -> Self {
        self.filters.push(format!("({expression})"));

        self
    }

    // ------------------------------------------------------------------
    // Geo (documents need a `_geo` field, see `Meili::GEO`)
    // ------------------------------------------------------------------

    /// Restrict results to within `meters` of a point.
    #[must_use]
    pub fn near(mut self, lat: f64, lng: f64, meters: f64) -> Self {
        self.filters.push(format!("_geoRadius({lat}, {lng}, {meters})"));

        self
    }

    /// Restrict results to a bounding box, given its top-right and bottom-left corners as
    /// `[lat, lng]`.
    #[must_use]
    pub fn within_box(mut self, top_right: [f64; 2], bottom_left: [f64; 2]) -> Self {
        let [tr_lat, tr_lng] = top_right;
        let [bl_lat, bl_lng] = bottom_left;

        self.filters
            .push(format!("_geoBoundingBox([{tr_lat}, {tr_lng}], [{bl_lat}, {bl_lng}])"));

        self
    }

    /// Sort by distance from a point, nearest first. Each hit then carries a `_geoDistance` in meters.
    #[must_use]
    pub fn order_by_distance(self, lat: f64, lng: f64) -> Self {
        self.order_by_distance_in(lat, lng, "asc")
    }

    /// [`MeiliQuery::order_by_distance`] with a direction, `asc` or `desc`.
    #[must_use]
    pub fn order_by_distance_in(mut self, lat: f64, lng: f64, direction: &str) -> Self {
        self.sort
            .push(format!("_geoPoint({lat}, {lng}):{}", direction_of(direction)));

        self
    }

    // ------------------------------------------------------------------
    // Sort & paging
    // ------------------------------------------------------------------

    /// Sort by an attribute, `asc` or `desc`. The attribute must be in `SORTABLE`.
    #[must_use]
    pub fn order_by(mut self, field: &str, direction: &str) -> Self {
        self.sort.push(format!("{field}:{}", direction_of(direction)));

        self
    }

    /// The most hits to return.
    #[must_use]
    pub fn limit(mut self, limit: u32) -> Self {
        self.limit = Some(limit);

        self
    }

    /// How many hits to skip.
    #[must_use]
    pub fn offset(mut self, offset: u32) -> Self {
        self.offset = Some(offset);

        self
    }

    // ------------------------------------------------------------------
    // Hybrid / vector search
    // ------------------------------------------------------------------

    /// Enable hybrid search with the configured embedder. `ratio` is the semantic ratio: 0 is
    /// keyword only, 1 is vector only.
    #[must_use]
    pub fn semantic(self, ratio: f64) -> Self {
        self.semantic_with(ratio, &crate::config::settings().embedder)
    }

    /// [`MeiliQuery::semantic`] with a named embedder.
    #[must_use]
    pub fn semantic_with(mut self, ratio: f64, embedder: &str) -> Self {
        self.hybrid = Some(json!({ "semanticRatio": ratio, "embedder": embedder }));

        self
    }

    /// The attributes to return, `attributesToRetrieve`. The model must tolerate the others missing.
    #[must_use]
    pub fn retrieve<S: Into<String>>(mut self, attributes: impl IntoIterator<Item = S>) -> Self {
        self.retrieve = Some(attributes.into_iter().map(Into::into).collect());

        self
    }

    /// The facets to count, which [`MeiliQuery::raw`] returns as the facet distribution.
    #[must_use]
    pub fn facets<S: Into<String>>(mut self, attributes: impl IntoIterator<Item = S>) -> Self {
        self.facets = Some(attributes.into_iter().map(Into::into).collect());

        self
    }

    /// `last`, `all` or `frequency`.
    #[must_use]
    pub fn matching_strategy(mut self, strategy: &str) -> Self {
        self.matching_strategy = Some(strategy.to_owned());

        self
    }

    // ------------------------------------------------------------------
    // Terminals
    // ------------------------------------------------------------------

    /// Run the search and return hydrated models.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch rejects the query or a hit does not fit the model.
    pub async fn search(&self, query: &str) -> Result<Vec<M>> {
        let result = M::index().search(query, self.compile()).await?;

        M::hydrate(result.get_hits())
    }

    /// Alias of `search("")` for a pure filter or browse query.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch rejects the query or a hit does not fit the model.
    pub async fn get(&self) -> Result<Vec<M>> {
        self.search("").await
    }

    /// The first matching model, or `None`.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch rejects the query or a hit does not fit the model.
    pub async fn first(&self) -> Result<Option<M>> {
        self.first_matching("").await
    }

    /// The first model matching the query text, or `None`.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch rejects the query or a hit does not fit the model.
    pub async fn first_matching(&self, query: &str) -> Result<Option<M>> {
        Ok(self.clone().limit(1).search(query).await?.into_iter().next())
    }

    /// Paginate the results into a Laravel Rust [`Paginator`], reading the page from the request.
    /// It uses Meilisearch's page mode, which reports an exact total.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch rejects the query or a hit does not fit the model.
    pub async fn paginate(&self, per_page: u32) -> Result<Paginator<M>> {
        self.paginate_matching(per_page, None, "").await
    }

    /// [`MeiliQuery::paginate`] for a query text, and a page given instead of read from the request.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch rejects the query or a hit does not fit the model.
    pub async fn paginate_matching(&self, per_page: u32, page: Option<u64>, query: &str) -> Result<Paginator<M>> {
        let (models, total, page) = self.fetch_page(per_page, page, query).await?;

        Ok(Paginator::new(models, total, u64::from(per_page), page))
    }

    async fn fetch_page(&self, per_page: u32, page: Option<u64>, query: &str) -> Result<(Vec<M>, u64, u64)> {
        let page = page.filter(|page| *page > 0).unwrap_or_else(pagination::current_page);

        let mut options = self.compile();

        if let Some(options) = options.as_object_mut() {
            options.remove("limit");
            options.remove("offset");
            options.insert("hitsPerPage".into(), json!(per_page));
            options.insert("page".into(), json!(page));
        }

        let result = M::index().search(query, options).await?;
        let total = result.get_total_hits().unwrap_or(0);

        Ok((M::hydrate(result.get_hits())?, total, page))
    }

    /// The raw search result (hits, facet distribution, totals), for when you need the metadata and
    /// not just hydrated models.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch rejects the query.
    pub async fn raw(&self, query: &str) -> Result<SearchResult> {
        M::index().search(query, self.compile()).await
    }

    /// Count the matching documents.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch rejects the query.
    pub async fn count(&self) -> Result<u64> {
        self.count_matching("").await
    }

    /// Count the documents matching a query text.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch rejects the query.
    pub async fn count_matching(&self, query: &str) -> Result<u64> {
        let mut options = self.compile();

        if let Some(options) = options.as_object_mut() {
            options.remove("limit");
            options.remove("offset");
            options.insert("page".into(), json!(1));
            options.insert("hitsPerPage".into(), json!(1));
        }

        let result = M::index().search(query, options).await?;

        Ok(result
            .get_total_hits()
            .or_else(|| result.get_estimated_total_hits())
            .unwrap_or(0))
    }

    /// Whether any document matches.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch rejects the query.
    pub async fn exists(&self) -> Result<bool> {
        self.exists_matching("").await
    }

    /// Whether any document matches a query text.
    ///
    /// # Errors
    ///
    /// Fails when Meilisearch rejects the query.
    pub async fn exists_matching(&self, query: &str) -> Result<bool> {
        let mut options = self.compile();

        if let Some(options) = options.as_object_mut() {
            options.insert("limit".into(), json!(1));
            options.remove("offset");
        }

        Ok(M::index().search(query, options).await?.get_hits_count() > 0)
    }

    /// Build the Meilisearch search options.
    pub fn compile(&self) -> Value {
        let mut options = Map::new();

        if !self.filters.is_empty() {
            options.insert("filter".into(), json!(self.filters.join(" AND ")));
        }

        if !self.sort.is_empty() {
            options.insert("sort".into(), json!(self.sort));
        }

        if let Some(limit) = self.limit {
            options.insert("limit".into(), json!(limit));
        }

        if let Some(offset) = self.offset {
            options.insert("offset".into(), json!(offset));
        }

        if let Some(hybrid) = &self.hybrid {
            options.insert("hybrid".into(), hybrid.clone());
        }

        if let Some(retrieve) = &self.retrieve {
            options.insert("attributesToRetrieve".into(), json!(retrieve));
        }

        if let Some(facets) = &self.facets {
            options.insert("facets".into(), json!(facets));
        }

        if let Some(strategy) = &self.matching_strategy {
            options.insert("matchingStrategy".into(), json!(strategy));
        }

        Value::Object(options)
    }
}

/// A query with a relation to eager-load, from [`MeiliQuery::with`]. Its terminals return the
/// models paired with what the relation resolved to: `None` for a hit whose key is missing or has no
/// related row.
#[derive(Debug)]
pub struct WithQuery<M, R> {
    query: MeiliQuery<M>,
    relation: BelongsToEloquent<M, R>,
}

impl<M, R> Clone for WithQuery<M, R> {
    fn clone(&self) -> Self {
        Self {
            query: self.query.clone(),
            relation: self.relation.clone(),
        }
    }
}

impl<M, R> WithQuery<M, R>
where
    M: Meili,
    R: Serialize + Clone + Send + 'static,
{
    /// Run the search and return each hit with its related model.
    ///
    /// # Errors
    ///
    /// Fails when the search does, or the relation's loader does.
    pub async fn search(&self, query: &str) -> Result<Vec<(M, Option<R>)>> {
        let models = self.query.search(query).await?;

        self.attach(models).await
    }

    /// Alias of `search("")`.
    ///
    /// # Errors
    ///
    /// Fails when the search does, or the relation's loader does.
    pub async fn get(&self) -> Result<Vec<(M, Option<R>)>> {
        self.search("").await
    }

    /// The first hit with its related model.
    ///
    /// # Errors
    ///
    /// Fails when the search does, or the relation's loader does.
    pub async fn first(&self) -> Result<Option<(M, Option<R>)>> {
        Ok(self.clone().limit(1).search("").await?.into_iter().next())
    }

    /// Paginate, with each hit's related model.
    ///
    /// # Errors
    ///
    /// Fails when the search does, or the relation's loader does.
    pub async fn paginate(&self, per_page: u32) -> Result<Paginator<(M, Option<R>)>> {
        let (models, total, page) = self.query.fetch_page(per_page, None, "").await?;
        let items = self.attach(models).await?;

        Ok(Paginator::new(items, total, u64::from(per_page), page))
    }

    /// The most hits to return.
    #[must_use]
    pub fn limit(mut self, limit: u32) -> Self {
        self.query = self.query.limit(limit);

        self
    }

    async fn attach(&self, models: Vec<M>) -> Result<Vec<(M, Option<R>)>> {
        let related = self.relation.load(&models).await?;

        Ok(models.into_iter().zip(related).collect())
    }
}

/// A value in a filter expression: text is quoted with `"` and `\` escaped, numbers and booleans are
/// not.
fn quote(value: &Value) -> String {
    match value {
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        Value::Null => "null".to_owned(),
        Value::String(text) => format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"")),
        other => format!("\"{}\"", other.to_string().replace('\\', "\\\\").replace('"', "\\\"")),
    }
}

fn direction_of(direction: &str) -> &'static str {
    if direction.eq_ignore_ascii_case("desc") {
        "desc"
    } else {
        "asc"
    }
}
