mod common;

use common::{Article, Product, cleanup, create};
use larameili::Meili;
use laravel::testing::prelude::*;
use serde_json::json;

fn without_models() -> Application {
    common::configure_with(larameili::LarameiliServiceProvider::new()).create()
}

#[laravel::test(app = create)]
async fn meili_sync_creates_every_registered_index_and_pushes_the_settings(app: Application) -> larameili::Result<()> {
    app.command("meili:sync")
        .await
        .assert_successful()
        .assert_output_contains("synced")
        .assert_output_contains("Article")
        .assert_output_contains(&Article::index_name())
        .assert_output_contains(&Product::index_name())
        .assert_output_contains("Done.");

    let settings = Article::index().get_settings().await?;

    assert_eq!(settings["filterableAttributes"], json!(["status", "author_id"]));
    assert!(Product::client().get_index(&common::Chunk::index_name()).await.is_ok());
    assert!(
        Product::client()
            .get_index(&common::Passage::index_name())
            .await
            .is_ok()
    );

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn meili_sync_takes_a_single_model_by_its_name(app: Application) -> larameili::Result<()> {
    app.command("meili:sync Product")
        .await
        .assert_successful()
        .assert_output_contains(&Product::index_name());

    assert!(Product::client().get_index(&Product::index_name()).await.is_ok());
    assert!(Product::client().get_index(&Article::index_name()).await.is_err());

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn meili_sync_takes_a_single_model_by_its_full_path(app: Application) -> larameili::Result<()> {
    let path = std::any::type_name::<Product>();

    app.command(&format!("meili:sync {path}"))
        .await
        .assert_successful()
        .assert_output_contains(&Product::index_name());

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn meili_sync_refuses_a_model_that_is_not_registered(app: Application) {
    app.command("meili:sync Nothing")
        .await
        .assert_failed()
        .assert_error_output_contains("Nothing is not a registered Meili model.");
}

#[laravel::test(app = without_models)]
async fn meili_sync_warns_when_there_is_nothing_to_sync(app: Application) {
    app.command("meili:sync")
        .await
        .assert_successful()
        .assert_error_output_contains("Nothing to sync.");
}

fn based() -> Application {
    let base = std::env::temp_dir().join(format!("larameili-test-{}", std::process::id()));

    std::fs::create_dir_all(&base).expect("a base directory");

    common::configure()
        .with_env("APP_BASE_PATH", base.to_string_lossy().to_string())
        .create()
}

#[laravel::test(app = based)]
async fn make_meili_writes_a_model_with_a_pluralised_snake_case_index(app: Application) {
    let path = laravel::config().app.base_path.join("src/meili/law_chunk.rs");

    let _ = std::fs::remove_file(&path);

    app.command("make:meili LawChunk").await.assert_successful();

    let content = std::fs::read_to_string(&path).expect("the model file");

    assert!(content.contains("pub struct LawChunk"));
    assert!(content.contains("impl Meili for LawChunk"));
    assert!(content.contains(r#"const INDEX: &'static str = "law_chunks";"#));

    app.command("make:meili LawChunk")
        .await
        .assert_failed()
        .assert_error_output_contains("already exists");

    app.command("make:meili lower").await.assert_failed();

    let _ = std::fs::remove_file(path);
}
