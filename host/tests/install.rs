//! The installed plugin in the host: off by default, so a host with no other payment package offers
//! no method and places no order; then a simple product bought through the storefront's checkout
//! and the (fake) Razorpay, on the host's migrated PostgreSQL database.

#[path = "../../tests/razorpay/mock.rs"]
#[allow(dead_code)]
mod mock;
#[path = "../../tests/razorpay/other_method.rs"]
#[allow(dead_code)]
mod other_method;
#[path = "../../tests/razorpay/support.rs"]
#[allow(dead_code)]
mod support;

use laravel::testing::prelude::*;
use rusty_register::models::sales::Order;

use mock::Razorpay;
use support::{Shopper, assert_settled, order_with, product, razorpay_envs, reload, sell_in_inr};

fn host(envs: Vec<(String, String)>) -> Application {
    let database = std::env::var("TEST_DATABASE_URL").ok();

    host::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs(database.iter().map(|url| ("DATABASE_URL", url.as_str())))
        .with_envs([
            ("APP_ENV", "testing"),
            ("BCRYPT_ROUNDS", "4"),
            ("BROADCAST_CONNECTION", "discard"),
            ("CACHE_STORE", "memory"),
            ("FEATURE_STORE", "memory"),
            ("MAIL_MAILER", "log"),
            ("OTEL_SDK_DISABLED", "true"),
            ("QUEUE_CONNECTION", "sync"),
            ("SEARCH_ENGINE", "database"),
            ("SESSION_DRIVER", "memory"),
            ("SMS_SENDER", "log"),
            ("WORKFLOW_STORE", "memory"),
        ])
        .with_envs(envs)
        .refresh_database()
        .seed_once(rusty_register::seeders::bagisto)
        .create()
}

/// The host as installed: no `RAZORPAY_*` settings at all.
fn installed() -> Application {
    host(Vec::new())
}

/// Enabled in test mode, with fictitious keys the fake Razorpay accepts.
fn enabled() -> Application {
    host(razorpay_envs(&[]))
}

#[laravel::test(app = installed)]
async fn the_installed_plugin_stays_out_of_checkout_until_enabled(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    app.assert_database_count("razorpay_payments", 0).await;
    sell_in_inr().await?;
    let product = product(&app, "19.99").await?;
    let shopper = Shopper::new(&app);

    // The core ships no payment method: with Razorpay off, checkout offers none, refuses
    // Razorpay and a code no package registered (a method the core used to ship).
    let listed = shopper.prepare(&product, false).await?;
    assert!(listed.is_empty(), "{listed:?}");
    shopper.choose("razorpay").await.assert_status(403);
    shopper.choose("cashondelivery").await.assert_status(403);

    // The plugin's settings are in the admin panel, once, whatever the core ships.
    let sections = rusty_register::support::core::config::get("core")
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter(|item| item["key"] == rusty_register_razorpay::admin::SECTION_KEY)
                .count()
        })
        .unwrap_or_default();
    assert_eq!(sections, 1);
    let admin = rusty_register::models::user::Admin::factory().create().await?;
    app.get(rusty_register::support::routes::url(
        "admin.configuration.index",
        vec!["sales".into(), "payment_methods".into()],
    )?)
    .with_session(serde_json::json!({ rusty_register::http::auth::admin::SESSION_KEY: admin.id }))
    .await
    .assert_ok()
    .assert_see_html("sales[payment_methods][razorpay][test_client_id]");

    shopper.assert_no_order_is_placed().await?;
    assert_eq!(Order::query().count().await?, 0);
    assert!(razorpay.requests().is_empty());
    println!("EVIDENCE scenario=host-disabled listed=[] orders=0");

    Ok(())
}

#[laravel::test(app = enabled)]
async fn a_simple_product_is_bought_with_razorpay(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "19.99").await?;

    let (shopper, _, order, payment) = order_with(&app, &product).await?;
    let payment = reload(&payment).await?;
    assert_eq!(payment.amount, 1999);

    let paid = razorpay.pay(payment.razorpay_order_id.as_deref().unwrap());
    shopper
        .return_signed(&payment, &paid)
        .await
        .assert_redirect_contains("/checkout/onepage/success");

    assert_settled(&order, &payment, &paid).await?;
    support::evidence("host-purchase", &order, &payment).await?;

    Ok(())
}
