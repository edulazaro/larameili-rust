mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::{Chunk, Law, cleanup, create};
use larameili::{BelongsToEloquent, Meili};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

static LOADS: AtomicUsize = AtomicUsize::new(0);

fn laws() -> Vec<Law> {
    vec![
        Law {
            external_id: "BOE-1".to_owned(),
            name: "Ley Uno".to_owned(),
        },
        Law {
            external_id: "BOE-2".to_owned(),
            name: "Ley Dos".to_owned(),
        },
    ]
}

/// The relation of the PHP `Chunk` fixture: `law_id` on the document, `external_id` on the law.
fn law() -> BelongsToEloquent<Chunk, Law> {
    Chunk::belongs_to_eloquent("law_id", "external_id", |keys: Vec<Value>| async move {
        LOADS.fetch_add(1, Ordering::SeqCst);

        Ok(laws()
            .into_iter()
            .filter(|law| keys.contains(&json!(law.external_id)))
            .collect())
    })
}

fn chunk(id: &str, law_id: Option<&str>) -> Chunk {
    Chunk {
        chunk_id: id.to_owned(),
        law_id: law_id.map(str::to_owned),
        text: format!("text {id}"),
    }
}

#[test]
fn the_relation_carries_the_keys() {
    let relation = law();

    assert_eq!(relation.foreign_key(), "law_id");
    assert_eq!(relation.owner_key(), "external_id");
}

#[tokio::test]
async fn a_relation_resolves_the_related_model() {
    let found = law().resolve(&chunk("1", Some("BOE-1"))).await.unwrap();

    assert_eq!(found.expect("a law").name, "Ley Uno");
}

#[tokio::test]
async fn a_key_with_no_related_row_resolves_to_none() {
    assert!(law().resolve(&chunk("1", Some("BOE-UNKNOWN"))).await.unwrap().is_none());
}

#[tokio::test]
async fn a_missing_foreign_key_resolves_to_none_without_calling_the_loader() {
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&calls);
    let relation = Chunk::belongs_to_eloquent("law_id", "external_id", move |_keys: Vec<Value>| {
        let seen = Arc::clone(&seen);

        async move {
            seen.fetch_add(1, Ordering::SeqCst);

            Ok(Vec::<Law>::new())
        }
    });

    assert!(relation.resolve(&chunk("1", None)).await.unwrap().is_none());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn loading_many_documents_calls_the_loader_once_with_unique_keys() {
    let calls = Arc::new(AtomicUsize::new(0));
    let keys_seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (seen, recorded) = (Arc::clone(&calls), Arc::clone(&keys_seen));

    let relation = Chunk::belongs_to_eloquent("law_id", "external_id", move |keys: Vec<Value>| {
        let (seen, recorded) = (Arc::clone(&seen), Arc::clone(&recorded));

        async move {
            seen.fetch_add(1, Ordering::SeqCst);
            *recorded.lock().unwrap() = keys;

            Ok(laws())
        }
    });

    let chunks = [
        chunk("a", Some("BOE-1")),
        chunk("b", Some("BOE-2")),
        chunk("c", Some("BOE-1")),
        chunk("d", None),
    ];
    let loaded = relation.load(&chunks).await.unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(*keys_seen.lock().unwrap(), [json!("BOE-1"), json!("BOE-2")]);
    assert_eq!(loaded[0].as_ref().unwrap().name, "Ley Uno");
    assert_eq!(loaded[1].as_ref().unwrap().name, "Ley Dos");
    assert_eq!(loaded[2].as_ref().unwrap().name, "Ley Uno");
    assert!(loaded[3].is_none());
}

#[tokio::test]
async fn a_loader_that_fails_is_a_relation_error() {
    let relation = Chunk::belongs_to_eloquent("law_id", "external_id", |_keys: Vec<Value>| async move {
        Err::<Vec<Law>, _>(laravel::Error::msg("the database is down"))
    });

    let error = relation.resolve(&chunk("1", Some("BOE-1"))).await.unwrap_err();

    assert!(matches!(error, larameili::LarameiliError::Relation(_)), "{error}");
    assert!(error.to_string().contains("the database is down"));
}

#[laravel::test(app = create)]
async fn with_pairs_each_hit_with_its_related_model_in_one_load(_app: Application) -> larameili::Result<()> {
    Chunk::sync().await?;
    Chunk::insert([
        chunk("a", Some("BOE-1")),
        chunk("b", Some("BOE-2")),
        chunk("c", Some("BOE-1")),
        chunk("d", None),
    ])
    .await?
    .expect("a task")
    .wait()
    .await?;

    LOADS.store(0, Ordering::SeqCst);

    let rows = Chunk::query()
        .where_raw("law_id EXISTS OR law_id NOT EXISTS")
        .with(law)
        .get()
        .await?;

    assert_eq!(rows.len(), 4);
    assert_eq!(LOADS.load(Ordering::SeqCst), 1);

    for (chunk, law) in &rows {
        match chunk.chunk_id.as_str() {
            "a" | "c" => assert_eq!(law.as_ref().unwrap().name, "Ley Uno"),
            "b" => assert_eq!(law.as_ref().unwrap().name, "Ley Dos"),
            _ => assert!(law.is_none()),
        }
    }

    let first = Chunk::query()
        .where_("law_id", "BOE-2")
        .with(law)
        .first()
        .await?
        .expect("a hit");

    assert_eq!(first.1.expect("a law").name, "Ley Dos");

    let page = Chunk::query().with(law).paginate(3).await?;

    assert_eq!(page.total(), 4);
    assert_eq!(page.items().len(), 3);

    let matched = Chunk::query().with(law).search("text b").await?;

    assert!(
        matched
            .iter()
            .any(|(chunk, law)| chunk.chunk_id == "b" && law.is_some())
    );

    cleanup().await;

    Ok(())
}
