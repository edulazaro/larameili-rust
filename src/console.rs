//! The commands: `meili:sync` and `make:meili`.

use laravel::console::{Console, command, escape_markup};
use laravel::container::Inject;
use laravel::str::Str;

use crate::provider::Indexes;

/// Create Meilisearch indexes and push the settings declared on your Meili models.
#[command("meili:sync")]
pub async fn sync(
    /// A single Meili model to sync, by its name
    model: Option<String>,
    console: &mut Console,
    indexes: Inject<Indexes>,
) -> laravel::Result<u8> {
    let chosen: Vec<_> = match model.as_deref() {
        Some(requested) => {
            let found: Vec<_> = indexes
                .0
                .iter()
                .filter(|registered| registered.is_named(requested))
                .cloned()
                .collect();

            if found.is_empty() {
                console.error(format!("{requested} is not a registered Meili model."));

                return Ok(1);
            }

            found
        }
        None => indexes.0.clone(),
    };

    if chosen.is_empty() {
        console.warn(
            "Nothing to sync. Pass a model, or register your models with LarameiliServiceProvider::new().index::<Model>().",
        );

        return Ok(0);
    }

    for registered in chosen {
        (registered.sync)().await?;

        console.markup(format!(
            "  <fg=green>synced</> {} -> {}",
            escape_markup(registered.name),
            escape_markup((registered.index_name)())
        ));
    }

    console.markup("<fg=green>Done.</>");

    Ok(0)
}

/// Create a new Meili model.
#[command("make:meili")]
pub async fn make(
    /// The name of the model
    name: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let name = name.trim().to_owned();

    let valid = name.len() >= 2
        && name.chars().next().is_some_and(|first| first.is_ascii_uppercase())
        && name.chars().all(|c| c.is_ascii_alphanumeric());

    if !valid {
        console.error("The name must be a valid type name (StudlyCase).");

        return Ok(1);
    }

    let path = laravel::config()
        .app
        .base_path
        .join("src/meili")
        .join(format!("{}.rs", name.snake()));

    if path.exists() {
        console.error("Meili model already exists!");

        return Ok(1);
    }

    let index = name.snake().plural();
    let content = STUB.replace("{{ class }}", &name).replace("{{ index }}", &index);

    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)?;
    }

    std::fs::write(&path, content)?;

    console.info(format!("Meili model created successfully at: {}", path.display()));
    console.info(
        "Tip: declare the module and register it with LarameiliServiceProvider::new().index::<Model>() to sync it.",
    );

    Ok(0)
}

const STUB: &str = include_str!("stubs/meili.stub");
