//! Orders paid with Razorpay through the storefront's checkout, from the cart and with buy now:
//! the order placed once by the core, one Razorpay order per order, the signed return checked
//! against Razorpay's own record, and the order paid, invoiced and recorded once.

use laravel::testing::prelude::*;
use rusty_register::models::sales::Order;
use rusty_register_razorpay::models::RazorpayPayment;
use serde_json::json;

use crate::mock::{KEY_ID, KEY_SECRET, Razorpay};
use crate::support::{
    Shopper, assert_settled, assert_unpaid, enabled, events_of, evidence, order_of, order_with, product, reload,
    sell_in_inr,
};

#[laravel::test(app = enabled)]
async fn a_cart_is_paid_with_razorpay(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "1169.10").await?;

    let shopper = Shopper::new(&app);
    let listed = shopper.checkout_with(&product, "razorpay").await?;
    assert!(listed.contains(&"razorpay".to_owned()), "{listed:?}");

    let page = shopper.place_order().await?;
    assert!(page.contains("/razorpay/checkout/"), "{page}");
    assert!(
        razorpay.requests().is_empty(),
        "nothing is sent while the order is placed"
    );

    let (order, payment) = order_of(&page).await?;
    assert_eq!(order.status.as_deref(), Some(Order::STATUS_PENDING_PAYMENT));
    assert_eq!(payment.amount, 116_910, "the amount in paise");
    assert_eq!(payment.currency, "INR");
    assert_eq!(payment.razorpay_order_id, None);
    assert_eq!(order.payment().first().await?.unwrap().method, "razorpay");

    let checkout = shopper.get(&page).await;
    checkout
        .assert_ok()
        .assert_see("data-razorpay-state=\"pay\"")
        .assert_see("https://checkout.razorpay.com/v1/checkout.js")
        .assert_see(KEY_ID)
        .assert_see("Plugin Test Shop")
        .assert_see("shopper@example.test")
        .assert_dont_see(KEY_SECRET)
        .assert_see("window.addEventListener('load', open)");

    let payment = reload(&payment).await?;
    let razorpay_order = razorpay.order(
        payment
            .razorpay_order_id
            .as_deref()
            .expect("the Razorpay order is kept"),
    );
    assert_eq!(razorpay_order.amount, 116_910);
    assert_eq!(razorpay_order.currency, "INR");
    assert_eq!(razorpay_order.receipt, payment.receipt);
    assert_eq!(razorpay_order.notes["reference"], payment.reference);
    assert_eq!(razorpay_order.notes["order_id"], order.id.to_string());
    assert_eq!(payment.key_id.as_deref(), Some(KEY_ID));
    checkout.assert_see(&razorpay_order.id);

    // Coming back to the page keeps the same Razorpay order.
    shopper.get(&page).await.assert_ok().assert_see(&razorpay_order.id);
    assert_eq!(razorpay.order_creations(), 1);

    let paid = razorpay.pay(&razorpay_order.id);
    shopper
        .return_signed(&payment, &paid)
        .await
        .assert_redirect_contains("/checkout/onepage/success");

    assert_settled(&order, &payment, &paid).await?;
    let events = events_of(&payment).await?;
    assert_eq!(events.last().map(|event| event.outcome.as_str()), Some("settled"));
    evidence("cart", &order, &payment).await?;

    // The paid order's page and return lead to the confirmation.
    shopper
        .get(&page)
        .await
        .assert_redirect_contains("/checkout/onepage/success");
    shopper
        .return_signed(&payment, &paid)
        .await
        .assert_redirect_contains("/checkout/onepage/success");
    assert_settled(&order, &payment, &paid).await?;

    Ok(())
}

#[laravel::test(app = enabled)]
async fn a_product_bought_now_is_paid_with_razorpay(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "19.99").await?;

    let shopper = Shopper::new(&app);
    let listed = shopper.prepare(&product, true).await?;
    assert!(listed.contains(&"razorpay".to_owned()), "{listed:?}");
    shopper.choose("razorpay").await.assert_ok();

    let page = shopper.place_order().await?;
    assert!(
        page.contains("/razorpay/checkout/") && page.contains("buy_now="),
        "{page}"
    );

    let (order, payment) = order_of(&page).await?;
    assert_eq!(payment.amount, 1999);
    let cart = rusty_register::models::checkout::Cart::find_or_fail(order.cart_id.unwrap() as u32).await?;
    assert_eq!(cart.is_buy_now, Some(true));

    shopper
        .get(&page)
        .await
        .assert_ok()
        .assert_see("data-razorpay-state=\"pay\"");
    let payment = reload(&payment).await?;
    let paid = razorpay.pay(payment.razorpay_order_id.as_deref().unwrap());

    shopper
        .return_signed(&payment, &paid)
        .await
        .assert_redirect_contains("/checkout/onepage/success");
    assert_settled(&order, &payment, &paid).await?;
    evidence("buy-now", &order, &payment).await?;

    Ok(())
}

#[laravel::test(app = enabled)]
async fn the_razorpay_order_is_for_the_exact_order_amount(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;

    for (price, paise) in [
        ("19.99", 1999),
        ("156.45", 15_645),
        ("1169.10", 116_910),
        ("250.00", 25_000),
    ] {
        let product = product(&app, price).await?;
        let (shopper, _, order, payment) = order_with(&app, &product).await?;
        let payment = reload(&payment).await?;

        assert_eq!(payment.amount, paise, "{price}");
        assert_eq!(
            razorpay.order(payment.razorpay_order_id.as_deref().unwrap()).amount,
            paise
        );

        let paid = razorpay.pay(payment.razorpay_order_id.as_deref().unwrap());
        shopper
            .return_signed(&payment, &paid)
            .await
            .assert_redirect_contains("/checkout/onepage/success");
        assert_settled(&order, &payment, &paid).await?;
    }

    Ok(())
}

#[laravel::test(app = enabled)]
async fn a_payment_waiting_for_its_capture_is_not_paid_until_razorpay_captures_it(
    app: Application,
) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "499.00").await?;
    let (shopper, page, order, payment) = order_with(&app, &product).await?;
    let payment = reload(&payment).await?;
    let razorpay_order = payment.razorpay_order_id.clone().unwrap();

    let authorized = razorpay.add_payment(Some(&razorpay_order), payment.amount, "INR", "authorized");
    shopper
        .return_signed(&payment, &authorized)
        .await
        .assert_redirect_contains("/razorpay/checkout/");
    assert_unpaid(&order, &payment).await?;

    let waiting = shopper.get(&page).await;
    waiting
        .assert_ok()
        .assert_see("data-razorpay-state=\"waiting\"")
        .assert_see("data-razorpay-waiting")
        .assert_dont_see("checkout.js");
    assert_unpaid(&order, &payment).await?;

    razorpay.set_status(&authorized, "captured");
    shopper
        .get(&page)
        .await
        .assert_redirect_contains("/checkout/onepage/success");
    assert_settled(&order, &payment, &authorized).await?;

    Ok(())
}

#[laravel::test(app = enabled)]
async fn a_shopper_who_paid_and_closed_the_page_is_settled_on_the_next_visit(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "499.00").await?;
    let (shopper, page, order, payment) = order_with(&app, &product).await?;
    let payment = reload(&payment).await?;

    // The return never reaches the shop.
    let paid = razorpay.pay(payment.razorpay_order_id.as_deref().unwrap());
    assert_unpaid(&order, &payment).await?;

    shopper
        .get(&page)
        .await
        .assert_redirect_contains("/checkout/onepage/success");
    assert_settled(&order, &payment, &paid).await?;
    assert!(
        events_of(&payment)
            .await?
            .iter()
            .any(|event| event.source == "check" && event.outcome == "settled")
    );

    Ok(())
}

#[laravel::test(app = enabled)]
async fn closing_razorpays_window_keeps_the_order_waiting_and_offers_to_pay_again(
    app: Application,
) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "499.00").await?;
    let (shopper, page, order, payment) = order_with(&app, &product).await?;

    shopper
        .get(&format!("/razorpay/fail/{}", payment.reference))
        .await
        .assert_redirect_contains("/razorpay/checkout/");
    let again = shopper.get(&page).await;
    again
        .assert_ok()
        .assert_see("data-razorpay-message")
        .assert_see("Razorpay payment has been cancelled.")
        .assert_see("data-razorpay-pay")
        .assert_dont_see("window.addEventListener('load', open)");
    assert_unpaid(&order, &payment).await?;
    assert_eq!(
        razorpay.order_creations(),
        1,
        "paying again uses the same Razorpay order"
    );

    let payment = reload(&payment).await?;
    let paid = razorpay.pay(payment.razorpay_order_id.as_deref().unwrap());
    shopper
        .return_signed(&payment, &paid)
        .await
        .assert_redirect_contains("/checkout/onepage/success");
    assert_settled(&order, &payment, &paid).await?;

    Ok(())
}

#[laravel::test(app = enabled)]
async fn a_canceled_order_is_no_longer_payable(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "499.00").await?;
    let shopper = Shopper::new(&app);
    shopper.checkout_with(&product, "razorpay").await?;
    let page = shopper.place_order().await?;
    let (order, _) = order_of(&page).await?;

    laravel::model::update!(Order::query().filter(Order::id.eq(order.id)) {
        status: Order::STATUS_CANCELED.to_owned(),
    })
    .await?;

    shopper
        .get(&page)
        .await
        .assert_ok()
        .assert_see("data-razorpay-state=\"error\"")
        .assert_see("This order can no longer be paid online.");
    assert!(razorpay.requests().is_empty());

    Ok(())
}

#[laravel::test(app = enabled)]
async fn a_payment_page_link_that_names_no_payment_is_not_found(app: Application) -> laravel::Result<()> {
    let _razorpay = Razorpay::start();

    app.get("/razorpay/checkout/1-00000000000000000000000000000000")
        .await
        .assert_not_found();
    app.post("/razorpay/return/1-00000000000000000000000000000000")
        .form(json!({}))
        .await
        .assert_not_found();
    app.get("/razorpay/fail/1-00000000000000000000000000000000")
        .await
        .assert_not_found();
    assert_eq!(RazorpayPayment::query().count().await?, 0);

    Ok(())
}
