use std::future::Future;
use std::pin::Pin;

use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;

use crate::error::Result;
use crate::meili::Meili;

type SyncFuture = Pin<Box<dyn Future<Output = Result<()>> + Send>>;

/// A model registered for `meili:sync`.
#[derive(Clone)]
pub(crate) struct Registered {
    pub(crate) name: &'static str,
    pub(crate) index_name: fn() -> String,
    pub(crate) sync: fn() -> SyncFuture,
}

impl Registered {
    /// Whether `requested` names this model: its full type path, or just its name.
    pub(crate) fn is_named(&self, requested: &str) -> bool {
        self.name == requested || self.name.rsplit("::").next() == Some(requested)
    }
}

/// The models `meili:sync` syncs when it is given none, the `indexes` of the PHP configuration.
#[derive(Clone, Default)]
pub struct Indexes(pub(crate) Vec<Registered>);

impl Indexes {
    /// The registered models' type names.
    pub fn names(&self) -> Vec<&'static str> {
        self.0.iter().map(|registered| registered.name).collect()
    }
}

/// Wires Larameili into the application: its configuration, the registered models and the
/// `meili:sync` and `make:meili` commands.
///
/// ```ignore
/// Application::configure().with_providers(|providers| {
///     providers.add(
///         LarameiliServiceProvider::new()
///             .index::<Article>()
///             .index::<Chunk>(),
///     );
/// })
/// ```
#[derive(Clone, Default)]
pub struct LarameiliServiceProvider {
    indexes: Indexes,
}

impl LarameiliServiceProvider {
    /// A provider with no models yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// List a model for `meili:sync`: the `indexes` array of the PHP configuration, which Rust cannot
    /// fill with class names.
    #[must_use]
    pub fn index<M: Meili>(mut self) -> Self {
        let name = std::any::type_name::<M>();

        if !self.indexes.0.iter().any(|registered| registered.name == name) {
            self.indexes.0.push(Registered {
                name,
                index_name: M::index_name,
                sync: || Box::pin(M::sync()),
            });
        }

        self
    }
}

impl ServiceProvider for LarameiliServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.instance(self.indexes.clone());

        app.discover(env!("CARGO_CRATE_NAME"));
    }
}
