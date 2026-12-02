//! The cases a real server cannot produce: an unreachable host, a server that answers with something
//! that is not Meilisearch, and a task that never finishes.

mod common;

use common::{Product, create};
use larameili::{LarameiliError, Meili};
use laravel::http::client;
use laravel::testing::prelude::*;
use serde_json::json;

#[laravel::test(app = create)]
async fn an_unreachable_host_is_a_connection_error(_app: Application) {
    let _http = client::fake().with("*", client::failed_connection());

    let error = Product::find(1).await.expect_err("no connection");

    assert!(matches!(error, LarameiliError::Connection(_)), "{error}");
    assert!(error.to_string().contains("could not be reached"));
}

#[laravel::test(app = create)]
async fn find_does_not_swallow_a_server_error_as_none(_app: Application) {
    let _http = client::fake().with("*", 500);

    let error = Product::find(1).await.expect_err("a server error");

    assert!(matches!(error, LarameiliError::Api { status: 500, .. }), "{error}");
}

#[laravel::test(app = create)]
async fn an_error_body_that_is_not_json_still_names_the_status(_app: Application) {
    let _http = client::fake().with("*", client::response().status(502).body("Bad gateway"));

    let error = Product::find(1).await.expect_err("a bad gateway");

    match error {
        LarameiliError::Api {
            status, message, code, ..
        } => {
            assert_eq!(status, 502);
            assert_eq!(message, "Bad gateway");
            assert!(code.is_empty());
        }
        other => panic!("{other}"),
    }
}

#[laravel::test(app = create)]
async fn the_error_of_meilisearch_keeps_its_code_and_message(_app: Application) {
    let _http = client::fake().with(
        "*",
        client::response().status(404).json(json!({
            "message": "Document `9` not found.",
            "code": "document_not_found",
            "type": "invalid_request",
            "link": "https://docs.meilisearch.com/errors#document_not_found"
        })),
    );

    assert!(
        Product::find(9)
            .await
            .expect("a missing document is not an error")
            .is_none()
    );

    let error = Product::index().get_document("9").await.expect_err("not found");

    assert_eq!(error.error_code(), Some("document_not_found"));
    assert!(error.to_string().contains("Document `9` not found."));
}

#[laravel::test(app = create)]
async fn waiting_for_a_task_that_never_finishes_times_out(_app: Application) {
    let http = client::fake().with(
        "*/tasks/7",
        json!({ "uid": 7, "indexUid": "products", "status": "processing", "type": "documentAdditionOrUpdate" }),
    );

    let error = Product::client()
        .wait_for_task(7, 120, 20)
        .await
        .expect_err("never finishes");

    assert!(
        matches!(
            error,
            LarameiliError::Timeout {
                task: 7,
                waited_ms: 120
            }
        ),
        "{error}"
    );

    assert!(http.sent().len() > 1, "it polled more than once");
}

#[laravel::test(app = create)]
async fn waiting_polls_until_the_task_finishes(_app: Application) {
    let _http = client::fake().with(
        "*/tasks/9",
        client::sequence()
            .push(json!({ "uid": 9, "status": "enqueued", "type": "indexCreation" }))
            .push(json!({ "uid": 9, "status": "processing", "type": "indexCreation" }))
            .push(json!({ "uid": 9, "status": "succeeded", "type": "indexCreation" })),
    );

    let task = Product::client()
        .wait_for_task(9, 5000, 1)
        .await
        .expect("a finished task");

    assert!(task.succeeded());
}

#[laravel::test(app = create)]
async fn sync_raises_when_the_settings_task_fails(_app: Application) {
    let _http = client::fake()
        .with(
            "*/indexes/*/settings",
            client::response().status(202).json(json!({
                "taskUid": 3, "indexUid": "products", "status": "enqueued", "type": "settingsUpdate"
            })),
        )
        .with(
            "*/tasks/3",
            json!({
                "uid": 3, "status": "failed", "type": "settingsUpdate",
                "error": { "message": "invalid settings", "code": "invalid_settings_embedders" }
            }),
        )
        .with("*/indexes/*", json!({ "uid": "products", "primaryKey": "id" }));

    let error = Product::sync().await.expect_err("a failed task");

    assert!(matches!(error, LarameiliError::TaskFailed(_)), "{error}");
    assert!(error.to_string().contains("invalid settings"));
}

#[laravel::test(app = create)]
async fn requests_carry_the_key_as_a_bearer_token(_app: Application) {
    let http = client::fake().with("*", json!({ "results": [] }));

    Product::all(5).await.expect("a list");

    http.assert_sent(|request| {
        request.url().contains("/indexes/")
            && request
                .header("authorization")
                .is_some_and(|value| value.contains("Bearer"))
    });
}
