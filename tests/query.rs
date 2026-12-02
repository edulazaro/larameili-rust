mod common;

use common::{Article, GlobalDoc};
use larameili::Meili;
use serde_json::json;

fn query() -> larameili::MeiliQuery<Article> {
    Article::query()
}

#[test]
fn an_equals_filter() {
    assert_eq!(
        query().where_("status", "published").compile()["filter"],
        r#"status = "published""#
    );
}

#[test]
fn an_operator_filter_on_a_number() {
    assert_eq!(query().where_op("year", ">", 2020).compile()["filter"], "year > 2020");
}

#[test]
fn where_in() {
    assert_eq!(
        query().where_in("author_id", [1, 2, 3]).compile()["filter"],
        "author_id IN [1, 2, 3]"
    );
}

#[test]
fn where_in_quotes_text() {
    assert_eq!(
        query().where_in("status", ["draft", "published"]).compile()["filter"],
        r#"status IN ["draft", "published"]"#
    );
}

#[test]
fn where_not() {
    assert_eq!(
        query().where_not("status", "draft").compile()["filter"],
        r#"status != "draft""#
    );
}

#[test]
fn where_raw_is_wrapped() {
    assert_eq!(
        query().where_raw("a = 1 OR b = 2").compile()["filter"],
        "(a = 1 OR b = 2)"
    );
}

#[test]
fn several_filters_are_joined_with_and() {
    let compiled = query()
        .where_("status", "published")
        .where_in("author_id", [1, 2])
        .compile();

    assert_eq!(compiled["filter"], r#"status = "published" AND author_id IN [1, 2]"#);
}

#[test]
fn a_boolean_is_not_quoted() {
    assert_eq!(query().where_("featured", true).compile()["filter"], "featured = true");
}

#[test]
fn quotes_and_backslashes_in_a_value_are_escaped() {
    assert_eq!(
        query().where_("title", r#"say "hi" \o/"#).compile()["filter"],
        r#"title = "say \"hi\" \\o/""#
    );
}

#[test]
fn order_by() {
    assert_eq!(
        query().order_by("published_at", "desc").compile()["sort"],
        json!(["published_at:desc"])
    );
}

#[test]
fn an_unknown_direction_is_ascending() {
    assert_eq!(
        query().order_by("price", "sideways").compile()["sort"],
        json!(["price:asc"])
    );
}

#[test]
fn limit_and_offset() {
    let compiled = query().limit(20).offset(40).compile();

    assert_eq!(compiled["limit"], 20);
    assert_eq!(compiled["offset"], 40);
}

#[test]
fn semantic_sets_the_hybrid_options_with_the_default_embedder() {
    let hybrid = query().semantic(0.5).compile()["hybrid"].clone();

    assert_eq!(hybrid["semanticRatio"], 0.5);
    assert_eq!(hybrid["embedder"], "default");
}

#[test]
fn semantic_with_names_the_embedder() {
    assert_eq!(
        query().semantic_with(0.8, "openai").compile()["hybrid"],
        json!({ "semanticRatio": 0.8, "embedder": "openai" })
    );
}

#[test]
fn retrieve_facets_and_the_matching_strategy() {
    let compiled = query()
        .retrieve(["id", "title"])
        .facets(["status"])
        .matching_strategy("all")
        .compile();

    assert_eq!(compiled["attributesToRetrieve"], json!(["id", "title"]));
    assert_eq!(compiled["facets"], json!(["status"]));
    assert_eq!(compiled["matchingStrategy"], "all");
}

#[test]
fn an_empty_query_compiles_to_empty_options() {
    assert_eq!(query().compile(), json!({}));
}

#[test]
fn near_compiles_a_geo_radius() {
    assert_eq!(
        query().near(41.38, 2.17, 5000.0).compile()["filter"],
        "_geoRadius(41.38, 2.17, 5000)"
    );
}

#[test]
fn order_by_distance() {
    assert_eq!(
        query().order_by_distance(41.38, 2.17).compile()["sort"],
        json!(["_geoPoint(41.38, 2.17):asc"])
    );
}

#[test]
fn within_box() {
    assert_eq!(
        query().within_box([41.5, 2.3], [41.3, 2.1]).compile()["filter"],
        "_geoBoundingBox([41.5, 2.3], [41.3, 2.1])"
    );
}

#[test]
fn the_settings_are_assembled_from_the_declared_constants() {
    let settings = Article::settings();

    assert_eq!(settings["searchableAttributes"], json!(["title", "body"]));
    assert_eq!(settings["filterableAttributes"], json!(["status", "author_id"]));
    assert_eq!(settings["sortableAttributes"], json!(["published_at", "view_count"]));
    assert_eq!(settings["synonyms"], json!({ "js": ["javascript"] }));
    assert!(settings.get("rankingRules").is_none());
    assert!(settings.get("distinctAttribute").is_none());
    assert!(settings.get("embedders").is_none());
}

#[test]
fn a_geo_model_adds_geo_to_filterable_and_sortable() {
    let settings = common::Product::settings();

    assert_eq!(settings["filterableAttributes"], json!(["category", "price", "_geo"]));
    assert_eq!(settings["sortableAttributes"], json!(["price", "_geo"]));
}

#[test]
fn the_primary_key_defaults_to_id() {
    assert_eq!(Article::primary_key_name(), "id");
    assert_eq!(common::Chunk::primary_key_name(), "chunk_id");
}

#[test]
fn the_key_of_a_document() {
    let article = common::article("abc", "Hello", common::Status::Draft, 1, 0);

    assert_eq!(article.get_key(), Some(json!("abc")));
}

#[test]
fn set_geo_sets_the_geo_attribute() {
    let mut product = common::product(1, "A", "tools", 1.0, 0.0, 0.0);

    product.set_geo(41.38, 2.17).expect("a geo model");

    assert_eq!(product.to_array()["_geo"], json!({ "lat": 41.38, "lng": 2.17 }));
}

#[test]
fn documents_hydrate_into_the_struct() {
    let docs = Article::hydrate([json!({ "id": "a", "title": "T", "status": "published", "author_id": 3 })]).unwrap();

    assert_eq!(docs[0].status, common::Status::Published);
    assert_eq!(docs[0].view_count, 0);
}

#[test]
fn a_document_that_does_not_fit_is_an_error() {
    assert!(Article::hydrate([json!({ "id": "a" })]).is_err());
}

#[test]
fn the_config_defaults_are_the_php_ones() {
    let config = larameili::LarameiliConfig::default();

    assert_eq!(config.host, "http://localhost:7700");
    assert_eq!(config.prefix, "");
    assert_eq!(config.embedder, "default");
    assert_eq!(config.key, None);
}

#[test]
fn an_index_name_has_no_prefix_without_an_application() {
    assert_eq!(Article::index_name(), "articles");
    assert_eq!(GlobalDoc::index_name(), "globals");
}
