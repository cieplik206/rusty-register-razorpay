//! Retries and concurrent requests: one order per cart, one Razorpay order per order whatever
//! answers are lost or requests overlap, and one settlement per order.

use laravel::testing::prelude::*;
use rusty_register::models::sales::Order;
use rusty_register_razorpay::models::RazorpayPayment;

use crate::mock::Razorpay;
use crate::support::{
    Shopper, assert_settled, enabled, invoices_of, order_of, order_with, product, reload, sell_in_inr, transactions_of,
};

#[laravel::test(app = enabled)]
async fn a_lost_answer_is_recovered_without_a_second_razorpay_order(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "499.00").await?;
    let shopper = Shopper::new(&app);
    shopper.checkout_with(&product, "razorpay").await?;
    let page = shopper.place_order().await?;
    let (order, payment) = order_of(&page).await?;

    razorpay.lose_next_order();
    shopper
        .get(&page)
        .await
        .assert_ok()
        .assert_see("data-razorpay-state=\"error\"")
        .assert_see("data-razorpay-retry");
    let after_loss = reload(&payment).await?;
    assert_eq!(after_loss.razorpay_order_id, None);
    assert_eq!(after_loss.order_requests, 1);
    assert_eq!(after_loss.order_claim, None, "the claim is released");
    assert_eq!(razorpay.orders().len(), 1, "Razorpay created the order all the same");

    shopper
        .get(&page)
        .await
        .assert_ok()
        .assert_see("data-razorpay-state=\"pay\"");
    let recovered = reload(&payment).await?;
    assert_eq!(
        razorpay.order_creations(),
        1,
        "the order is found by its receipt, not created again"
    );
    assert_eq!(
        recovered.razorpay_order_id.as_deref(),
        Some(razorpay.orders()[0].id.as_str())
    );
    assert!(
        razorpay
            .requests()
            .iter()
            .any(|request| request.contains("/orders?receipt=")),
        "{:?}",
        razorpay.requests()
    );

    let paid = razorpay.pay(recovered.razorpay_order_id.as_deref().unwrap());
    shopper
        .return_signed(&recovered, &paid)
        .await
        .assert_redirect_contains("/checkout/onepage/success");
    assert_settled(&order, &payment, &paid).await?;

    Ok(())
}

#[laravel::test(app = enabled)]
async fn concurrent_page_loads_create_one_razorpay_order(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "499.00").await?;
    let shopper = Shopper::new(&app);
    shopper.checkout_with(&product, "razorpay").await?;
    let page = shopper.place_order().await?;
    let (_, payment) = order_of(&page).await?;

    let (first, second, third) = tokio::join!(shopper.get(&page), shopper.get(&page), shopper.get(&page));

    for response in [&first, &second, &third] {
        response.assert_ok();
        let html = response.text();
        assert!(
            html.contains("data-razorpay-state=\"pay\"") || html.contains("data-razorpay-state=\"preparing\""),
            "{html}"
        );
    }
    assert_eq!(razorpay.order_creations(), 1);
    assert_eq!(razorpay.orders().len(), 1);
    assert_eq!(
        reload(&payment).await?.razorpay_order_id.as_deref(),
        Some(razorpay.orders()[0].id.as_str())
    );

    Ok(())
}

#[laravel::test(app = enabled)]
async fn concurrent_returns_settle_the_order_once(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "499.00").await?;
    let (shopper, _, order, payment) = order_with(&app, &product).await?;
    let payment = reload(&payment).await?;
    let paid = razorpay.pay(payment.razorpay_order_id.as_deref().unwrap());

    let (first, second) = tokio::join!(
        shopper.return_signed(&payment, &paid),
        shopper.return_signed(&payment, &paid)
    );
    first.assert_redirect_contains("/checkout/onepage/success");
    second.assert_redirect_contains("/checkout/onepage/success");

    assert_settled(&order, &payment, &paid).await?;
    assert_eq!(transactions_of(&order).await?.len(), 1);
    assert_eq!(invoices_of(&order).await?.len(), 1);

    Ok(())
}

#[laravel::test(app = enabled)]
async fn a_repeated_order_submission_ends_on_the_same_order_and_payment_page(app: Application) -> laravel::Result<()> {
    let _razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "499.00").await?;
    let shopper = Shopper::new(&app);
    shopper.checkout_with(&product, "razorpay").await?;

    let (first, second) = tokio::join!(shopper.submit_order(), shopper.submit_order());
    let pages: Vec<String> = [first?, second?]
        .iter()
        .filter_map(|response| response.json()["data"]["redirect_url"].as_str().map(str::to_owned))
        .filter(|url| url.contains("/razorpay/checkout/"))
        .collect();

    assert!(!pages.is_empty());
    assert!(pages.iter().all(|page| *page == pages[0]), "{pages:?}");
    assert_eq!(Order::query().count().await?, 1, "one order");
    assert_eq!(RazorpayPayment::query().count().await?, 1, "one payment");

    // A later submission of the same, now inactive, cart places nothing new.
    shopper.submit_order().await?;
    assert_eq!(Order::query().count().await?, 1);
    assert_eq!(RazorpayPayment::query().count().await?, 1);

    Ok(())
}
