mod common;

use common::{Article, Product, cleanup, configure, seed_products};
use larameili::Meili;
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;
use laravel::pagination::Paginator;
use laravel::testing::prelude::*;

struct Routes;

impl ServiceProvider for Routes {
    fn register(&self, app: &mut Registrar) {
        app.routing().web(|route| {
            route.get("/products", products);
        });
    }
}

async fn products() -> laravel::Result<Json<Paginator<Product>>> {
    Ok(Json(Product::query().order_by("price", "asc").paginate(2).await?))
}

fn routed() -> Application {
    configure()
        .with_providers(|providers| {
            providers.add(Routes);
        })
        .create()
}

#[laravel::test(app = routed)]
async fn paginate_reads_the_page_from_the_request(app: Application) -> larameili::Result<()> {
    Article::sync().await?;
    Product::sync().await?;
    seed_products().await;

    app.get("/products")
        .header("accept", "application/json")
        .await
        .assert_ok()
        .assert_json_path("total", 3)
        .assert_json_path("current_page", 1)
        .assert_json_path("data.0.name", "Red Widget");

    app.get("/products?page=2")
        .header("accept", "application/json")
        .await
        .assert_ok()
        .assert_json_path("current_page", 2)
        .assert_json_path("data.0.name", "Green Gadget");

    cleanup().await;

    Ok(())
}
