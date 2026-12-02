use laravel::config::Section;

/// The package's configuration, the equivalent of `config/larameili.php`.
///
/// The keys and the defaults are the PHP package's. `host` and `key` read the same
/// `MEILISEARCH_HOST` and `MEILISEARCH_KEY` variables Laravel Scout uses, so an application that
/// already talks to Meilisearch needs nothing else. `indexes` is not here: Rust has no class names to
/// list, so the models are registered in the provider with
/// [`LarameiliServiceProvider::index`](crate::LarameiliServiceProvider::index).
///
/// ```ignore
/// use larameili::LarameiliConfig;
///
/// Application::configure().with_config(|config, _| {
///     config.section_mut::<LarameiliConfig>().prefix = "staging_".to_owned();
/// })
/// ```
#[derive(Debug, Clone, Section)]
pub struct LarameiliConfig {
    /// The Meilisearch host.
    #[env("MEILISEARCH_HOST", default = "http://localhost:7700")]
    pub host: String,

    /// The master or API key.
    #[env("MEILISEARCH_KEY")]
    pub key: Option<String>,

    /// Prepended to every model's index name. Useful to keep environments apart, such as
    /// `staging_`. A model can opt out with `const PREFIXED: bool = false;`.
    #[env("MEILISEARCH_PREFIX", default = "")]
    pub prefix: String,

    /// The embedder hybrid search uses when a query calls `semantic()` without naming one. It must
    /// match a key a model declares in `embedders()`.
    #[env("MEILISEARCH_EMBEDDER", default = "default")]
    pub embedder: String,
}

/// Reads the package's configuration, or its defaults when there is no application.
pub(crate) fn settings() -> LarameiliConfig {
    if laravel::context::Context::current().is_none() {
        return LarameiliConfig::default();
    }

    laravel::config().get::<LarameiliConfig>().cloned().unwrap_or_default()
}
