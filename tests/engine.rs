mod common;

use common::{Article, Chunk, Passage, Product, Status, article, cleanup, create, product, seed_products};
use larameili::{LarameiliError, Meili};
use laravel::testing::prelude::*;
use serde_json::json;

#[laravel::test(app = create)]
async fn sync_creates_the_index_and_applies_the_declared_settings(_app: Application) -> larameili::Result<()> {
    Product::sync().await?;

    let settings = Product::index().get_settings().await?;

    assert!(
        settings["filterableAttributes"]
            .as_array()
            .unwrap()
            .contains(&json!("category"))
    );
    assert!(
        settings["filterableAttributes"]
            .as_array()
            .unwrap()
            .contains(&json!("_geo"))
    );
    assert_eq!(settings["searchableAttributes"], json!(["name"]));

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn sync_is_safe_to_run_repeatedly(_app: Application) -> larameili::Result<()> {
    Article::sync().await?;
    Article::sync().await?;

    let settings = Article::index().get_settings().await?;

    assert_eq!(settings["synonyms"], json!({ "js": ["javascript"] }));

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn the_index_is_created_with_the_models_primary_key(_app: Application) -> larameili::Result<()> {
    Chunk::sync().await?;

    let index = Chunk::client().get_index(&Chunk::index_name()).await?;

    assert_eq!(index["primaryKey"], "chunk_id");

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn find_returns_the_document_or_none(_app: Application) -> larameili::Result<()> {
    Product::sync().await?;
    seed_products().await;

    assert_eq!(Product::find(1).await?.expect("a product").name, "Red Widget");
    assert!(Product::find(999).await?.is_none());

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn find_on_a_missing_index_is_an_error_not_none(_app: Application) -> larameili::Result<()> {
    let error = Article::find("abc")
        .await
        .expect_err("a missing index is not a missing document");

    assert!(error.is_index_not_found(), "{error}");

    Ok(())
}

fn wrong_key() -> Application {
    common::configure()
        .with_config(|config, _| {
            config.section_mut::<larameili::LarameiliConfig>().key = Some("not-the-key".to_owned());
        })
        .create()
}

#[laravel::test(app = wrong_key)]
async fn a_wrong_key_is_an_error_not_none(_app: Application) -> larameili::Result<()> {
    let error = Product::find(1).await.expect_err("an unauthorized key");

    assert!(matches!(error, LarameiliError::Api { status: 403, .. }), "{error}");

    Ok(())
}

#[laravel::test(app = create)]
async fn create_save_and_delete(_app: Application) -> larameili::Result<()> {
    Article::sync().await?;

    let created = Article::create(json!({ "id": "xyz", "title": "Hello", "status": "draft", "author_id": 1 })).await?;

    assert_eq!(created.title, "Hello");

    // `create` does not wait, so the document shows up once Meilisearch has run the task.
    let mut saved = None;

    for _ in 0..100 {
        saved = Article::find("xyz").await?;

        if saved.is_some() {
            break;
        }

        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    assert_eq!(saved.expect("saved").title, "Hello");

    let mut found = Article::find("xyz").await?.expect("saved");

    found.title = "New title".to_owned();
    found.save_and_wait().await?;

    assert_eq!(Article::find("xyz").await?.expect("updated").title, "New title");

    let deleted = found.delete_and_wait().await?.expect("a task");

    assert!(deleted.succeeded());
    assert!(Article::find("xyz").await?.is_none());

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn create_refuses_a_document_that_does_not_fit_and_sends_nothing(_app: Application) -> larameili::Result<()> {
    Article::sync().await?;

    let error = Article::create(json!({ "id": "x" }))
        .await
        .expect_err("a missing title");

    assert!(matches!(error, LarameiliError::Decode(_)), "{error}");
    assert_eq!(Article::query().count().await?, 0);

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn a_document_without_a_key_is_not_deleted(_app: Application) -> larameili::Result<()> {
    #[derive(serde::Serialize, serde::Deserialize)]
    struct Keyless {
        name: String,
    }

    impl Meili for Keyless {
        const INDEX: &'static str = "keyless";
    }

    let keyless = Keyless { name: "x".to_owned() };

    assert!(keyless.delete().await?.is_none());

    Ok(())
}

#[laravel::test(app = create)]
async fn filter_and_sort(_app: Application) -> larameili::Result<()> {
    Product::sync().await?;
    seed_products().await;

    let tools = Product::query()
        .where_("category", "tools")
        .order_by("price", "desc")
        .get()
        .await?;

    assert_eq!(tools.iter().map(|product| product.id).collect::<Vec<_>>(), [2, 1]);

    let cheap = Product::query()
        .where_op("price", "<", 25)
        .order_by("price", "asc")
        .get()
        .await?;

    assert_eq!(cheap.iter().map(|product| product.id).collect::<Vec<_>>(), [1, 2]);

    let either = Product::query().where_in("category", ["toys", "tools"]).count().await?;

    assert_eq!(either, 3);

    let not_toys = Product::query().where_not("category", "toys").count().await?;

    assert_eq!(not_toys, 2);

    let raw = Product::query().where_raw("price = 10 OR price = 30").count().await?;

    assert_eq!(raw, 2);

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn search_matches_text_and_first_returns_one(_app: Application) -> larameili::Result<()> {
    Product::sync().await?;
    seed_products().await;

    let widgets = Product::query().search("widget").await?;

    assert_eq!(widgets.len(), 2);

    let gadget = Product::query().first_matching("gadget").await?.expect("a hit");

    assert_eq!(gadget.id, 3);
    assert!(Product::query().first_matching("nothing like it").await?.is_none());
    assert!(Product::query().first().await?.is_some());

    let plain = Product::search("widget").await?;

    assert_eq!(plain.len(), 2);

    let raw = Product::search_with("", json!({ "filter": "category = toys" })).await?;

    assert_eq!(raw.len(), 1);

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn synonyms_are_applied(_app: Application) -> larameili::Result<()> {
    Article::sync().await?;

    let mut javascript = article("1", "Learning javascript", Status::Published, 1, 0);

    javascript.body = Some("Closures".to_owned());
    javascript.save_and_wait().await?;

    assert_eq!(Article::query().search("js").await?.len(), 1);

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn count_and_exists(_app: Application) -> larameili::Result<()> {
    Product::sync().await?;
    seed_products().await;

    assert_eq!(Product::query().where_("category", "tools").count().await?, 2);
    assert_eq!(Product::query().count_matching("gadget").await?, 1);
    assert!(Product::query().where_("category", "toys").exists().await?);
    assert!(!Product::query().where_("category", "nope").exists().await?);
    assert!(Product::query().exists_matching("widget").await?);

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn limit_and_offset_page_through_the_hits(_app: Application) -> larameili::Result<()> {
    Product::sync().await?;
    seed_products().await;

    let first = Product::query().order_by("price", "asc").limit(2).get().await?;
    let rest = Product::query()
        .order_by("price", "asc")
        .limit(2)
        .offset(2)
        .get()
        .await?;

    assert_eq!(first.iter().map(|product| product.id).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(rest.iter().map(|product| product.id).collect::<Vec<_>>(), [3]);

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn paginate_reports_an_exact_total(_app: Application) -> larameili::Result<()> {
    Product::sync().await?;
    seed_products().await;

    let page = Product::query().order_by("price", "asc").paginate(2).await?;

    assert_eq!(page.total(), 3);
    assert_eq!(page.items().len(), 2);
    assert_eq!(page.last_page(), 2);
    assert!(page.has_more_pages());

    let second = Product::query()
        .order_by("price", "asc")
        .paginate_matching(2, Some(2), "")
        .await?;

    assert_eq!(second.items().len(), 1);
    assert_eq!(second.items()[0].id, 3);
    assert!(!second.has_more_pages());

    let matching = Product::query().paginate_matching(10, Some(1), "widget").await?;

    assert_eq!(matching.total(), 2);

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn facets_come_back_in_the_raw_result(_app: Application) -> larameili::Result<()> {
    Article::sync().await?;
    Article::insert([
        article("1", "One", Status::Published, 1, 0),
        article("2", "Two", Status::Published, 2, 0),
        article("3", "Three", Status::Draft, 2, 0),
    ])
    .await?
    .expect("a task")
    .wait()
    .await?;

    let result = Article::query().facets(["status", "author_id"]).raw("").await?;
    let facets = result.get_facet_distribution();

    assert_eq!(facets["status"], json!({ "published": 2, "draft": 1 }));
    assert_eq!(facets["author_id"], json!({ "1": 1, "2": 2 }));
    assert_eq!(result.get_estimated_total_hits(), Some(3));
    assert_eq!(result.get_hits_count(), 3);

    let narrowed = Article::query()
        .where_("author_id", 2)
        .facets(["status"])
        .raw("")
        .await?
        .get_facet_distribution();

    assert_eq!(narrowed["status"], json!({ "published": 1, "draft": 1 }));

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn a_geo_radius_excludes_far_documents(_app: Application) -> larameili::Result<()> {
    Product::sync().await?;
    seed_products().await;

    let near = Product::query()
        .near(41.39, 2.17, 5000.0)
        .order_by_distance(41.39, 2.17)
        .get()
        .await?;

    let ids: Vec<i64> = near.iter().map(|product| product.id).collect();

    assert!(ids.contains(&1) && ids.contains(&2));
    assert!(!ids.contains(&3));
    assert!(near[0].distance.is_some_and(|meters| meters < 5000.0));

    let boxed = Product::query().within_box([41.5, 2.3], [41.3, 2.1]).get().await?;

    assert_eq!(boxed.len(), 2);

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn a_geo_point_set_on_a_document_is_stored(_app: Application) -> larameili::Result<()> {
    Product::sync().await?;

    let mut place = product(7, "Cafe", "food", 3.0, 0.0, 0.0);

    place.set_geo(41.3874, 2.1686)?;
    place.save_and_wait().await?;

    let found = Product::query().near(41.3874, 2.1686, 100.0).get().await?;

    assert_eq!(found.len(), 1);

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn dates_and_lists_are_read_with_the_casts(_app: Application) -> larameili::Result<()> {
    Article::sync().await?;

    let task = Article::index()
        .add_documents(
            vec![json!({
                "id": "d", "title": "Dated", "status": "published", "author_id": 1,
                "published_at": 1_700_000_000, "tags": "[\"a\",\"b\"]"
            })],
            "id",
        )
        .await?;

    Article::wait_for_task(&task, 10_000).await?;

    let found = Article::find("d").await?.expect("a document");

    assert_eq!(found.published_at.expect("a date").as_second(), 1_700_000_000);
    assert_eq!(found.tags, ["a", "b"]);

    found.save_and_wait().await?;

    let written = Article::index().get_document("d").await?;

    assert_eq!(written["published_at"], "2023-11-14T22:13:20Z");
    assert_eq!(written["tags"], json!(["a", "b"]));

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn update_many_changes_only_the_given_fields(_app: Application) -> larameili::Result<()> {
    Product::sync().await?;
    seed_products().await;

    let task = Product::update_many([json!({ "id": 1, "price": 99.0 })])
        .await?
        .expect("a task");

    Product::wait_for_task(&task, 20_000).await?;

    let found = Product::find(1).await?.expect("a product");

    assert!((found.price - 99.0).abs() < f64::EPSILON);
    assert_eq!(found.name, "Red Widget");

    let task = Product::update(json!({ "id": 2, "name": "Navy Widget" }))
        .await?
        .expect("a task");

    task.wait().await?;

    assert_eq!(Product::find(2).await?.expect("a product").name, "Navy Widget");
    assert!((Product::find(2).await?.expect("a product").price - 20.0).abs() < f64::EPSILON);

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn bulk_calls_with_nothing_are_no_ops(_app: Application) -> larameili::Result<()> {
    assert!(Product::insert(Vec::<Product>::new()).await?.is_none());
    assert!(Product::update_many(Vec::<serde_json::Value>::new()).await?.is_none());
    assert!(Product::destroy(Vec::<i64>::new()).await?.is_none());

    Ok(())
}

#[laravel::test(app = create)]
async fn destroy_delete_where_and_truncate(_app: Application) -> larameili::Result<()> {
    Product::sync().await?;
    seed_products().await;

    let task = Product::delete_where(r#"category = "toys""#).await?;

    Product::wait_for_task(&task, 20_000).await?;

    assert!(Product::find(3).await?.is_none());
    assert!(Product::find(1).await?.is_some());

    let task = Product::destroy([1]).await?.expect("a task");

    Product::wait_for_task(&task, 20_000).await?;

    assert!(Product::find(1).await?.is_none());

    let task = Product::truncate().await?;

    Product::wait_for_task(&task, 20_000).await?;

    assert_eq!(Product::query().count().await?, 0);
    assert!(Product::client().get_index(&Product::index_name()).await.is_ok());

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn import_sends_documents_in_batches(_app: Application) -> larameili::Result<()> {
    Product::sync().await?;

    let documents = (1..=25).map(|id| product(id, &format!("Item {id}"), "bulk", id as f64, 0.0, 0.0));
    let imported = Product::import_in_batches(documents, 10, true).await?;

    assert_eq!(imported, 25);
    assert_eq!(Product::query().count().await?, 25);

    let more = Product::import((26..=27).map(|id| product(id, "Late", "bulk", 1.0, 0.0, 0.0))).await?;

    assert_eq!(more, 2);
    assert_eq!(Product::query().count().await?, 27);

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn an_import_that_meilisearch_rejects_is_an_error_when_it_waits(_app: Application) -> larameili::Result<()> {
    Article::sync().await?;

    let rejected = || {
        vec![article(
            "cómo-instalar-rust",
            "Cómo instalar Rust",
            Status::Published,
            1,
            0,
        )]
    };

    let error = Article::import(rejected())
        .await
        .expect_err("an id with an accent is refused");

    assert!(matches!(error, LarameiliError::TaskFailed(_)), "{error}");
    assert!(error.to_string().contains("[invalid_document_id]"), "{error}");
    assert!(error.to_string().contains("cómo-instalar-rust"), "{error}");

    let sent = Article::import_in_batches(rejected(), 10, false).await?;

    assert_eq!(sent, 1, "without waiting the count is what was sent");

    let task = Article::insert(rejected()).await?.expect("a task").wait().await?;

    assert!(task.failed());
    assert_eq!(Article::query().count().await?, 0);

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn all_lists_without_searching(_app: Application) -> larameili::Result<()> {
    Product::sync().await?;
    seed_products().await;

    assert_eq!(Product::all(50).await?.len(), 3);
    assert_eq!(Product::all_from(2, 1).await?.len(), 2);

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn the_prefix_keeps_environments_apart_and_a_model_can_opt_out(_app: Application) -> larameili::Result<()> {
    let prefix = laravel::config()
        .get::<larameili::LarameiliConfig>()
        .unwrap()
        .prefix
        .clone();

    assert_eq!(Article::index_name(), format!("{prefix}articles"));
    assert_eq!(common::GlobalDoc::index_name(), "globals");

    Ok(())
}

#[laravel::test(app = create)]
async fn a_hybrid_search_with_no_semantic_weight_runs_the_keyword_search(_app: Application) -> larameili::Result<()> {
    Passage::sync().await?;

    let settings = Passage::index().get_settings().await?;

    assert_eq!(settings["embedders"]["default"]["source"], "userProvided");
    assert_eq!(settings["embedders"]["default"]["dimensions"], 3);

    Passage::insert([
        json!({ "id": 1, "text": "cancel a subscription", "_vectors": { "default": [1.0, 0.0, 0.0] } }),
        json!({ "id": 2, "text": "update a card", "_vectors": { "default": [0.0, 1.0, 0.0] } }),
    ])
    .await?
    .expect("a task")
    .wait()
    .await?;

    let hits = Passage::query().semantic(0.0).search("subscription").await?;

    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, 1);

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn a_task_that_fails_is_returned_not_raised(_app: Application) -> larameili::Result<()> {
    Product::sync().await?;

    let task = Product::delete_where("not_filterable = 1").await?;
    let finished = Product::wait_for_task(&task, 10_000).await?;

    assert!(finished.failed());
    assert_eq!(
        finished.error.as_ref().expect("a reason")["code"],
        "invalid_document_filter"
    );

    cleanup().await;

    Ok(())
}

#[laravel::test(app = create)]
async fn waiting_for_a_task_resolves_it(_app: Application) -> larameili::Result<()> {
    Product::sync().await?;

    let task = Product::insert([product(1, "A", "x", 1.0, 0.0, 0.0)])
        .await?
        .expect("a task");
    let finished = task.wait_for(10_000, 10).await?;

    assert!(finished.succeeded());
    assert!(finished.is_finished());
    assert_eq!(finished.uid, task.uid);
    assert_eq!(finished.kind, "documentAdditionOrUpdate");

    cleanup().await;

    Ok(())
}
