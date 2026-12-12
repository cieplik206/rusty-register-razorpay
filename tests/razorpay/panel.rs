//! The plugin's settings in the admin panel (`Sales › Payment Methods › Razorpay`): listed once
//! whatever the core ships, under the built-in method's codes, channels, locales and validation,
//! showing what the panel saved and never the environment, and followed by checkout.

use laravel::testing::prelude::*;
use rusty_register::http::auth;
use rusty_register::models::core::CoreConfig;
use rusty_register::models::user::Admin;
use rusty_register::payment::gateways;
use rusty_register::support::core::config;
use rusty_register::support::{routes, translator};
use rusty_register_razorpay::admin::{self, SECTION_KEY};
use serde_json::{Value, json};

use crate::mock::{KEY_ID, KEY_SECRET, Razorpay, WEBHOOK_SECRET};
use crate::other_method;
use crate::support::{
    Shopper, enabled, enabled_beside_another_method, panel, product, sell_in_inr, with_panel_settings,
};

fn page() -> String {
    routes::url(
        "admin.configuration.index",
        vec!["sales".into(), "payment_methods".into()],
    )
    .unwrap()
}

fn store() -> String {
    routes::url(
        "admin.configuration.store",
        vec!["sales".into(), "payment_methods".into()],
    )
    .unwrap()
}

async fn admin_session() -> laravel::Result<Value> {
    let admin = Admin::factory().create().await?;

    Ok(json!({ auth::admin::SESSION_KEY: admin.id }))
}

/// The props of the panel's Inertia page.
fn props(response: &laravel::testing::TestResponse) -> Value {
    let text = response.text();
    let start = text
        .find("<script data-page=\"app\" type=\"application/json\">")
        .expect("an Inertia page");
    let json = &text[start..];
    let json = &json[json.find('>').unwrap() + 1..];
    let json = &json[..json.find("</script>").unwrap()];
    let page: Value = serde_json::from_str(json).expect("the page's JSON");

    page["props"].clone()
}

/// The plugin's section among the payment methods the edit screen shows.
fn razorpay_section(props: &Value) -> Value {
    let children = props["systemConfig"]["active"]["children"]
        .as_array()
        .expect("the payment methods");
    let sections: Vec<&Value> = children.iter().filter(|child| child["key"] == SECTION_KEY).collect();

    assert_eq!(sections.len(), 1, "the section is shown once");
    sections[0].clone()
}

fn sections_in_config() -> usize {
    config::get("core")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter(|item| item["key"] == SECTION_KEY).count())
        .unwrap_or_default()
}

/// A save of the plugin's section for the default channel in English.
fn form(fields: Value) -> Value {
    json!({
        "channel": "default",
        "locale": "en",
        "sales": { "payment_methods": { "razorpay": fields } },
    })
}

async fn row(field: &str) -> laravel::Result<Option<CoreConfig>> {
    CoreConfig::query()
        .filter(CoreConfig::code.eq(format!("{SECTION_KEY}.{field}")))
        .first()
        .await
}

#[laravel::test(app = enabled)]
async fn the_panel_lists_the_razorpay_section_once(app: Application) -> laravel::Result<()> {
    assert_eq!(sections_in_config(), 1);

    let before = config::get("core").cloned();
    admin::register();
    admin::register();
    assert_eq!(
        config::get("core").cloned(),
        before,
        "registering again changes nothing"
    );
    assert_eq!(sections_in_config(), 1);

    let response = app.get(page()).with_session(admin_session().await?).await;
    response.assert_ok();

    let section = razorpay_section(&props(&response));
    assert_eq!(section["name"], "Razorpay");
    assert_eq!(section["info"], "Accept payments through Razorpay.");

    let fields = section["fields"].as_array().expect("the section's fields");
    let names: Vec<&str> = fields.iter().filter_map(|field| field["name"].as_str()).collect();
    assert_eq!(
        names,
        [
            "active",
            "title",
            "description",
            "image",
            "merchant_name",
            "merchant_desc",
            "client_id",
            "client_secret",
            "sandbox",
            "test_client_id",
            "test_client_secret",
            "sort",
        ]
    );

    // Each label is a key the panel translates, or the plugin's own string: never a key the core
    // no longer has.
    for field in fields {
        for label in [&field["title"], &field["info"]] {
            let Some(label) = label.as_str().filter(|label| !label.is_empty()) else {
                continue;
            };
            assert!(
                !label.contains("::") || translator::has_in(label, "en"),
                "{} has an untranslated label {label}",
                field["name"]
            );
        }
    }

    response
        .assert_see_html("sales[payment_methods][razorpay][test_client_secret]")
        .assert_see_html("sales[payment_methods][razorpay][merchant_desc]");

    Ok(())
}

#[laravel::test(app = enabled)]
async fn the_form_shows_what_the_panel_saved_and_never_the_environment(app: Application) -> laravel::Result<()> {
    let session = admin_session().await?;

    let response = app.get(page()).with_session(session.clone()).await;
    response.assert_ok();
    let values = props(&response)["systemConfig"]["values"].clone();

    // Nothing saved: the plugin's own defaults, never the environment's keys and secrets.
    assert!(config::is_truthy(&values[format!("{SECTION_KEY}.sandbox")]), "{values}");
    assert_eq!(values[format!("{SECTION_KEY}.title")], "Razorpay");
    assert!(values[format!("{SECTION_KEY}.test_client_id")].is_null(), "{values}");
    assert!(
        values[format!("{SECTION_KEY}.test_client_secret")].is_null(),
        "{values}"
    );

    for environment in [KEY_ID, KEY_SECRET, WEBHOOK_SECRET, "Plugin Test Shop"] {
        response.assert_dont_see(environment);
    }

    app.post(store())
        .with_session(session.clone())
        .json(form(json!({
            "active": "1",
            "title": "Razorpay saved in the panel",
            "sort": "3",
            "sandbox": "1",
            "test_client_id": "rzp_test_SavedInThePanel",
            "merchant_name": "Panel Merchant",
        })))
        .await
        .assert_redirect()
        .assert_session_has(
            "success",
            translator::trans("admin::app.configuration.index.save-message", &[]),
        );

    let response = app.get(page()).with_session(session).await;
    response
        .assert_ok()
        .assert_see("Razorpay saved in the panel")
        .assert_see("rzp_test_SavedInThePanel")
        .assert_see("Panel Merchant");

    for environment in [KEY_ID, KEY_SECRET, WEBHOOK_SECRET, "Plugin Test Shop"] {
        response.assert_dont_see(environment);
    }

    Ok(())
}

#[laravel::test(app = with_panel_settings)]
async fn saving_the_form_keeps_codes_channels_and_locales_and_checkout_follows_it(
    app: Application,
) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;

    app.post(store())
        .with_session(admin_session().await?)
        .json(form(json!({
            "active": "1",
            "title": "Razorpay UPI and cards",
            "description": "Pay with Razorpay",
            "merchant_name": "Panel Merchant",
            "merchant_desc": "Order from the panel's shop",
            "sandbox": "1",
            "test_client_id": KEY_ID,
            "test_client_secret": KEY_SECRET,
            "sort": "4",
        })))
        .await
        .assert_redirect()
        .assert_session_has(
            "success",
            translator::trans("admin::app.configuration.index.save-message", &[]),
        );

    let title = row("title").await?.expect("the title is saved");
    assert_eq!(title.value, "Razorpay UPI and cards");
    assert_eq!(title.channel_code.as_deref(), Some("default"));
    assert_eq!(
        title.locale_code.as_deref(),
        Some("en"),
        "the title is saved per locale"
    );

    let key = row("test_client_id").await?.expect("the key is saved");
    assert_eq!(key.value, KEY_ID);
    assert_eq!(key.channel_code.as_deref(), Some("default"));
    assert_eq!(key.locale_code, None, "the key is the same in every locale");

    let active = row("active").await?.expect("the switch is saved");
    assert_eq!(active.value, "1");

    let listing = gateways::find("razorpay").unwrap().listing().await?;
    assert_eq!(listing.title, "Razorpay UPI and cards");
    assert_eq!(listing.description, "Pay with Razorpay");
    assert_eq!(listing.sort, 4);

    let product = product(&app, "250.00").await?;
    let shopper = Shopper::new(&app);
    let listed = shopper.prepare(&product, false).await?;
    assert_eq!(listed, ["razorpay"]);

    let (shopper, page, order, payment) = crate::support::order_with(&app, &product).await?;
    shopper
        .get(&page)
        .await
        .assert_ok()
        .assert_see("Panel Merchant")
        .assert_see(KEY_ID)
        .assert_dont_see(KEY_SECRET);

    let payment = crate::support::reload(&payment).await?;
    let paid = razorpay.pay(payment.razorpay_order_id.as_deref().unwrap());
    shopper
        .return_signed(&payment, &paid)
        .await
        .assert_redirect_contains("/checkout/onepage/success");
    crate::support::assert_settled(&order, &payment, &paid).await?;

    Ok(())
}

#[laravel::test(app = enabled)]
async fn the_panel_never_switches_off_the_stores_last_payment_method(app: Application) -> laravel::Result<()> {
    let _razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "499.00").await?;

    // Razorpay is the only method a package registers: the core refuses the save that would leave
    // checkout with none.
    app.post(store())
        .with_session(admin_session().await?)
        .json(form(json!({ "active": "0" })))
        .await
        .assert_redirect()
        .assert_session_has(
            "error",
            translator::trans("admin::app.configuration.index.enable-at-least-one-payment", &[]),
        );
    assert!(row("active").await?.is_none(), "nothing is saved");

    let shopper = Shopper::new(&app);
    assert_eq!(shopper.prepare(&product, false).await?, ["razorpay"]);

    Ok(())
}

#[laravel::test(app = enabled_beside_another_method)]
async fn the_panels_status_switch_takes_razorpay_out_of_checkout(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "499.00").await?;

    let shopper = Shopper::new(&app);
    assert_eq!(
        shopper.prepare(&product, false).await?,
        [other_method::CODE, "razorpay"]
    );

    // Another method stays on, so the switch is saved.
    app.post(store())
        .with_session(admin_session().await?)
        .json(form(json!({ "active": "0" })))
        .await
        .assert_redirect()
        .assert_session_has(
            "success",
            translator::trans("admin::app.configuration.index.save-message", &[]),
        );
    let active = row("active").await?.expect("the switch is saved");
    assert_eq!(active.value, "0");
    assert_eq!(active.channel_code.as_deref(), Some("default"));
    assert_eq!(active.locale_code, None);

    let shopper = Shopper::new(&app);
    assert_eq!(shopper.prepare(&product, false).await?, [other_method::CODE]);
    shopper.choose("razorpay").await.assert_status(403);
    shopper.assert_no_order_is_placed().await?;
    assert!(razorpay.requests().is_empty(), "{:?}", razorpay.requests());

    Ok(())
}

#[laravel::test(app = enabled)]
async fn the_form_validates_like_the_built_in_section(app: Application) -> laravel::Result<()> {
    // The rules are the built-in section's, word for word; its `required_if:active,1` names the
    // switch without the section's prefix, so the core never applies it, as before.
    let session = admin_session().await?;

    app.post(store())
        .with_session(session.clone())
        .header("accept", "application/json")
        .json(form(json!({
            "active": "1",
            "title": "",
            "description": "a".repeat(201),
            "sort": "first",
        })))
        .await
        .assert_unprocessable()
        .assert_invalid(&[
            "sales.payment_methods.razorpay.description",
            "sales.payment_methods.razorpay.sort",
        ]);

    assert!(row("description").await?.is_none());
    assert!(row("sort").await?.is_none());

    Ok(())
}

#[laravel::test(app = enabled)]
async fn rows_saved_before_the_upgrade_load_into_the_form(app: Application) -> laravel::Result<()> {
    panel(&[
        ("merchant_name", "Merchant saved by the built-in method"),
        ("test_client_id", "rzp_test_SavedBeforeTheUpgrade"),
    ])
    .await?;

    app.get(page())
        .with_session(admin_session().await?)
        .await
        .assert_ok()
        .assert_see("Merchant saved by the built-in method")
        .assert_see("rzp_test_SavedBeforeTheUpgrade");

    Ok(())
}
