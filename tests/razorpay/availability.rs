//! When checkout offers Razorpay: off by default, never without a key pair of the active mode,
//! only for carts in rupees, and listed with the settings of the environment over the panel's.
//! The core ships no payment method of its own: with Razorpay off and no other payment package,
//! checkout offers nothing and places no order.

use laravel::testing::prelude::*;
use rusty_register::payment::gateways;

use crate::mock::Razorpay;
use crate::other_method;
use crate::support::{
    Shopper, disabled, disabled_beside_another_method, enabled, enabled_beside_another_method, live_with_a_test_key,
    panel, product, sell_in, sell_in_inr, with_panel_settings, without_keys,
};

async fn listed(app: &Application) -> laravel::Result<(Shopper<'_>, Vec<String>)> {
    let product = product(app, "499.00").await?;
    let shopper = Shopper::new(app);
    let listed = shopper.prepare(&product, false).await?;

    Ok((shopper, listed))
}

/// Razorpay off and no other payment package: checkout lists no method, refuses Razorpay and a
/// code no package registered (a method the core used to ship), and places no order.
async fn offers_nothing(app: &Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    let (shopper, listed) = listed(app).await?;

    assert!(listed.is_empty(), "the core ships no method of its own: {listed:?}");
    shopper.choose("razorpay").await.assert_status(403);
    shopper.choose("cashondelivery").await.assert_status(403);
    shopper.assert_no_order_is_placed().await?;
    assert!(razorpay.requests().is_empty(), "{:?}", razorpay.requests());

    Ok(())
}

#[laravel::test(app = disabled)]
async fn reports_can_name_payments_without_a_stored_title(_app: Application) -> laravel::Result<()> {
    let core = rusty_register::support::core::load().await?;
    assert_eq!(
        rusty_register::payment::display_title(&core, "razorpay", None),
        "Razorpay"
    );
    assert!(!rusty_register::payment::is_offline("razorpay"));
    Ok(())
}

#[laravel::test(app = disabled)]
async fn an_installed_plugin_offers_nothing_until_enabled(app: Application) -> laravel::Result<()> {
    app.assert_database_count("razorpay_payments", 0).await;
    app.assert_database_count("razorpay_events", 0).await;
    sell_in_inr().await?;

    offers_nothing(&app).await
}

#[laravel::test(app = without_keys)]
async fn an_enabled_plugin_without_keys_offers_nothing(app: Application) -> laravel::Result<()> {
    sell_in_inr().await?;

    offers_nothing(&app).await
}

#[laravel::test(app = with_panel_settings)]
async fn the_cores_placeholder_keys_never_enable_the_method(app: Application) -> laravel::Result<()> {
    // No key in the environment and none saved in the panel: whatever defaults the core ships
    // in its configuration files are not keys.
    sell_in_inr().await?;

    offers_nothing(&app).await
}

#[laravel::test(app = live_with_a_test_key)]
async fn a_test_key_never_runs_in_live_mode(app: Application) -> laravel::Result<()> {
    sell_in_inr().await?;

    offers_nothing(&app).await
}

#[laravel::test(app = enabled)]
async fn a_cart_in_another_currency_is_not_offered_razorpay(app: Application) -> laravel::Result<()> {
    sell_in("USD").await?;

    offers_nothing(&app).await
}

#[laravel::test(app = enabled)]
async fn an_enabled_plugin_is_listed_and_can_be_chosen(app: Application) -> laravel::Result<()> {
    let _razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "499.00").await?;
    let shopper = Shopper::new(&app);

    let listed = shopper.prepare(&product, false).await?;
    assert_eq!(
        listed,
        ["razorpay"],
        "listed once, and alone without other payment packages"
    );

    let chosen = shopper.choose("razorpay").await;
    chosen.assert_ok();
    assert_eq!(chosen.json()["cart"]["payment_method"], "razorpay");

    Ok(())
}

#[laravel::test(app = enabled)]
async fn the_plugin_registers_one_method_under_the_built_in_code(_app: Application) -> laravel::Result<()> {
    let codes: Vec<String> = gateways::all()
        .iter()
        .map(|gateway| gateway.code().to_owned())
        .collect();
    assert_eq!(codes, ["razorpay"]);

    let listing = gateways::find("razorpay").unwrap().listing().await?;
    assert_eq!(listing.title, "Razorpay");
    assert!(listing.image.contains("razorpay.png"), "{}", listing.image);
    assert_eq!(listing.sort, 2);

    Ok(())
}

#[laravel::test(app = with_panel_settings)]
async fn an_upgraded_shop_keeps_the_settings_it_saved_in_the_panel(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    panel(&[
        ("sandbox", "1"),
        ("test_client_id", crate::mock::KEY_ID),
        ("test_client_secret", crate::mock::KEY_SECRET),
        ("client_id", "rzp_live_NeverUsedInTests"),
        ("client_secret", "never-used-in-tests"),
        ("title", "Razorpay (UPI, cards)"),
        ("description", "Pay securely with Razorpay"),
        ("merchant_name", "Panel Merchant"),
        ("sort", "5"),
    ])
    .await?;

    let listing = gateways::find("razorpay").unwrap().listing().await?;
    assert_eq!(listing.title, "Razorpay (UPI, cards)");
    assert_eq!(listing.description, "Pay securely with Razorpay");
    assert_eq!(listing.sort, 5);

    let product = product(&app, "250.00").await?;
    let (shopper, page, order, payment) = crate::support::order_with(&app, &product).await?;
    shopper
        .get(&page)
        .await
        .assert_ok()
        .assert_see("Panel Merchant")
        .assert_see(crate::mock::KEY_ID)
        .assert_dont_see(crate::mock::KEY_SECRET)
        .assert_dont_see("rzp_live_NeverUsedInTests");

    let payment = crate::support::reload(&payment).await?;
    let paid = razorpay.pay(payment.razorpay_order_id.as_deref().unwrap());
    shopper
        .return_signed(&payment, &paid)
        .await
        .assert_redirect_contains("/checkout/onepage/success");
    crate::support::assert_settled(&order, &payment, &paid).await?;

    Ok(())
}

#[laravel::test(app = disabled_beside_another_method)]
async fn razorpay_switched_off_leaves_another_method_taking_orders(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let (shopper, listed) = listed(&app).await?;

    assert_eq!(listed, [other_method::CODE]);
    shopper.choose("razorpay").await.assert_status(403);

    shopper.choose(other_method::CODE).await.assert_ok();
    let next = shopper.place_order().await?;
    assert!(next.contains("/checkout/onepage/success"), "{next}");

    let order = rusty_register::models::sales::Order::query()
        .first()
        .await?
        .expect("the other method placed the order");
    let method = order.payment().first().await?.expect("the order's payment").method;
    assert_eq!(method, other_method::CODE);
    app.assert_database_count("razorpay_payments", 0).await;
    assert!(razorpay.requests().is_empty(), "{:?}", razorpay.requests());

    Ok(())
}

#[laravel::test(app = enabled_beside_another_method)]
async fn razorpay_is_listed_once_beside_another_method(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let (shopper, listed) = listed(&app).await?;

    // By their sort order: the other method's 1, then Razorpay's 2.
    assert_eq!(listed, [other_method::CODE, "razorpay"]);

    shopper.choose(other_method::CODE).await.assert_ok();
    shopper.place_order().await?;
    app.assert_database_count("razorpay_payments", 0).await;
    assert!(
        razorpay.requests().is_empty(),
        "choosing another method never reaches Razorpay"
    );

    let shopper = Shopper::new(&app);
    let product = product(&app, "499.00").await?;
    shopper.checkout_with(&product, "razorpay").await?;
    let page = shopper.place_order().await?;
    assert!(page.contains("/razorpay/checkout/"), "{page}");
    app.assert_database_count("razorpay_payments", 1).await;

    Ok(())
}
