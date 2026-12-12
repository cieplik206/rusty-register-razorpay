//! Razorpay's webhook: signed with its own secret, read again from Razorpay's API before anything
//! is settled, and a repeated delivery changes nothing.

use laravel::testing::prelude::*;

use crate::mock::{Razorpay, WEBHOOK_SECRET};
use crate::support::{
    assert_settled, assert_unpaid, deliver_webhook, enabled, events_of, order_with, product, reload, sell_in_inr,
    without_webhook,
};

#[laravel::test(app = enabled)]
async fn a_captured_payment_reported_by_webhook_pays_the_order_once(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "499.00").await?;
    let (_, _, order, payment) = order_with(&app, &product).await?;
    let payment = reload(&payment).await?;
    let paid = razorpay.pay(payment.razorpay_order_id.as_deref().unwrap());

    let (body, signature) = razorpay.webhook("payment.captured", &paid, WEBHOOK_SECRET);
    deliver_webhook(&app, body.clone(), &signature, "evt_PluginSuite0001")
        .await
        .assert_ok();
    assert_settled(&order, &payment, &paid).await?;

    deliver_webhook(&app, body, &signature, "evt_PluginSuite0001")
        .await
        .assert_ok();
    let (body, signature) = razorpay.webhook("order.paid", &paid, WEBHOOK_SECRET);
    deliver_webhook(&app, body, &signature, "evt_PluginSuite0002")
        .await
        .assert_ok();
    assert_settled(&order, &payment, &paid).await?;

    let outcomes: Vec<(String, Option<String>, String)> = events_of(&payment)
        .await?
        .into_iter()
        .filter(|event| event.source == "webhook")
        .map(|event| (event.source, event.event_id, event.outcome))
        .collect();
    assert_eq!(
        outcomes,
        [
            (
                "webhook".to_owned(),
                Some("evt_PluginSuite0001".to_owned()),
                "settled".to_owned()
            ),
            (
                "webhook".to_owned(),
                Some("evt_PluginSuite0002".to_owned()),
                "already_paid".to_owned()
            ),
        ]
    );

    Ok(())
}

#[laravel::test(app = enabled)]
async fn a_webhook_is_believed_only_as_far_as_razorpays_api_confirms_it(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "499.00").await?;
    let (_, _, order, payment) = order_with(&app, &product).await?;
    let payment = reload(&payment).await?;
    let authorized = razorpay.add_payment(
        payment.razorpay_order_id.as_deref(),
        payment.amount,
        "INR",
        "authorized",
    );

    // The body claims a capture; Razorpay's API says the payment is only authorized.
    let (body, _) = razorpay.webhook("payment.captured", &authorized, WEBHOOK_SECRET);
    let lying = body.replace("\"authorized\"", "\"captured\"");
    let signature = rusty_register_razorpay::client::sign(WEBHOOK_SECRET, lying.as_bytes());
    deliver_webhook(&app, lying, &signature, "evt_PluginSuite0003")
        .await
        .assert_ok();
    assert_unpaid(&order, &payment).await?;

    // A bad signature is refused outright.
    razorpay.set_status(&authorized, "captured");
    let (body, _) = razorpay.webhook("payment.captured", &authorized, WEBHOOK_SECRET);
    let forged = rusty_register_razorpay::client::sign("not-the-webhook-secret", body.as_bytes());
    deliver_webhook(&app, body.clone(), &forged, "evt_PluginSuite0004")
        .await
        .assert_status(401);
    assert_unpaid(&order, &payment).await?;

    // Razorpay out of reach: the delivery fails, so Razorpay sends it again later.
    razorpay.set_unreachable(true);
    let signature = rusty_register_razorpay::client::sign(WEBHOOK_SECRET, body.as_bytes());
    deliver_webhook(&app, body.clone(), &signature, "evt_PluginSuite0005")
        .await
        .assert_status(503);
    assert_unpaid(&order, &payment).await?;

    razorpay.set_unreachable(false);
    deliver_webhook(&app, body, &signature, "evt_PluginSuite0005")
        .await
        .assert_ok();
    assert_settled(&order, &payment, &authorized).await?;

    Ok(())
}

#[laravel::test(app = enabled)]
async fn a_webhook_of_an_unknown_order_changes_nothing(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let stray = razorpay.add_payment(Some("order_NotFromThisShop"), 49_900, "INR", "captured");

    let (body, signature) = razorpay.webhook("payment.captured", &stray, WEBHOOK_SECRET);
    deliver_webhook(&app, body, &signature, "evt_PluginSuite0006")
        .await
        .assert_ok();
    app.assert_database_count("razorpay_events", 0).await;
    app.assert_database_count("order_transactions", 0).await;

    Ok(())
}

#[laravel::test(app = without_webhook)]
async fn without_a_webhook_secret_the_endpoint_is_not_there(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    let stray = razorpay.add_payment(Some("order_NotFromThisShop"), 49_900, "INR", "captured");
    let (body, signature) = razorpay.webhook("payment.captured", &stray, WEBHOOK_SECRET);

    deliver_webhook(&app, body, &signature, "evt_PluginSuite0007")
        .await
        .assert_not_found();

    Ok(())
}
