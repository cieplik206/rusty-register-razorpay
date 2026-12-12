//! Returns that pay nothing: a bad or missing signature, a payment of another Razorpay order, of
//! another amount or currency, one Razorpay did not take money for, one that already paid an
//! order, and Razorpay out of reach. The order keeps waiting with no transaction and no invoice.

use laravel::model::create;
use laravel::testing::prelude::*;
use rusty_register::models::sales::{Order, OrderComment, OrderTransaction};
use serde_json::json;

use crate::mock::Razorpay;
use crate::support::{
    Shopper, assert_settled, assert_unpaid, enabled, events_of, order_with, product, reload, sell_in_inr,
    transactions_of,
};

async fn last_outcome(payment: &rusty_register_razorpay::models::RazorpayPayment) -> laravel::Result<String> {
    Ok(events_of(payment)
        .await?
        .last()
        .map(|event| event.outcome.clone())
        .unwrap_or_default())
}

#[laravel::test(app = enabled)]
async fn a_return_with_a_bad_signature_pays_nothing(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "499.00").await?;
    let (shopper, page, order, payment) = order_with(&app, &product).await?;
    let payment = reload(&payment).await?;
    let razorpay_order = payment.razorpay_order_id.clone().unwrap();
    // A payment id the shopper's browser claims, which Razorpay holds for nothing of this shop.
    let paid = razorpay.add_payment(Some("order_Elsewhere"), payment.amount, "INR", "captured");

    shopper
        .return_from_razorpay(
            &payment,
            json!({
                "razorpay_payment_id": paid,
                "razorpay_order_id": razorpay_order,
                "razorpay_signature": rusty_register_razorpay::client::sign("not-the-secret", format!("{razorpay_order}|{paid}").as_bytes()),
            }),
        )
        .await
        .assert_redirect_contains("/razorpay/checkout/");
    assert_unpaid(&order, &payment).await?;
    assert_eq!(last_outcome(&payment).await?, "bad_signature");
    assert!(
        !razorpay.requests().iter().any(|request| request.contains("/payments/")),
        "a bad signature is refused before Razorpay is asked"
    );

    shopper
        .return_from_razorpay(
            &payment,
            json!({ "razorpay_payment_id": paid, "razorpay_order_id": razorpay_order }),
        )
        .await
        .assert_redirect_contains("/razorpay/checkout/");
    assert_eq!(last_outcome(&payment).await?, "incomplete");
    assert_unpaid(&order, &payment).await?;

    // The page shows what went wrong instead of opening Razorpay's window again.
    shopper
        .get(&page)
        .await
        .assert_ok()
        .assert_see("Something went wrong.")
        .assert_dont_see("window.addEventListener('load', open)");

    Ok(())
}

#[laravel::test(app = enabled)]
async fn a_payment_of_another_razorpay_order_pays_nothing(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "499.00").await?;
    let (_, _, other_order, other_payment) = order_with(&app, &product).await?;
    let (shopper, _, order, payment) = order_with(&app, &product).await?;
    let (other_payment, payment) = (reload(&other_payment).await?, reload(&payment).await?);
    let other_razorpay_order = other_payment.razorpay_order_id.clone().unwrap();
    let ours = payment.razorpay_order_id.clone().unwrap();

    // A genuinely signed payment of the other order, returned to this one.
    let paid_for_other = razorpay.pay(&other_razorpay_order);
    shopper
        .return_from_razorpay(
            &payment,
            json!({
                "razorpay_payment_id": paid_for_other,
                "razorpay_order_id": other_razorpay_order,
                "razorpay_signature": Razorpay::signature(&other_razorpay_order, &paid_for_other),
            }),
        )
        .await
        .assert_redirect_contains("/razorpay/checkout/");
    assert_eq!(last_outcome(&payment).await?, "ignored_other_order");

    // Even signed for this order, Razorpay's record names the other order.
    shopper
        .return_from_razorpay(
            &payment,
            json!({
                "razorpay_payment_id": paid_for_other,
                "razorpay_order_id": ours,
                "razorpay_signature": Razorpay::signature(&ours, &paid_for_other),
            }),
        )
        .await
        .assert_redirect_contains("/razorpay/checkout/");
    assert_eq!(last_outcome(&payment).await?, "ignored_mismatch");

    assert_unpaid(&order, &payment).await?;
    assert_unpaid(&other_order, &other_payment).await?;

    Ok(())
}

#[laravel::test(app = enabled)]
async fn a_payment_of_another_amount_or_currency_pays_nothing(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "499.00").await?;
    let (shopper, _, order, payment) = order_with(&app, &product).await?;
    let payment = reload(&payment).await?;
    let ours = payment.razorpay_order_id.clone().unwrap();

    let short = razorpay.add_payment(Some(&ours), payment.amount - 1, "INR", "captured");
    shopper
        .return_signed(&payment, &short)
        .await
        .assert_redirect_contains("/razorpay/checkout/");
    assert_eq!(last_outcome(&payment).await?, "ignored_mismatch");

    let dollars = razorpay.add_payment(Some(&ours), payment.amount, "USD", "captured");
    shopper
        .return_signed(&payment, &dollars)
        .await
        .assert_redirect_contains("/razorpay/checkout/");
    assert_eq!(last_outcome(&payment).await?, "ignored_mismatch");

    assert_unpaid(&order, &payment).await?;

    Ok(())
}

#[laravel::test(app = enabled)]
async fn a_payment_razorpay_did_not_take_money_for_pays_nothing(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "499.00").await?;
    let (shopper, page, order, payment) = order_with(&app, &product).await?;
    let payment = reload(&payment).await?;
    let ours = payment.razorpay_order_id.clone().unwrap();

    let failed = razorpay.add_payment(Some(&ours), payment.amount, "INR", "failed");
    shopper
        .return_signed(&payment, &failed)
        .await
        .assert_redirect_contains("/razorpay/checkout/");
    assert_eq!(last_outcome(&payment).await?, "failed");
    shopper
        .get(&page)
        .await
        .assert_ok()
        .assert_see("Razorpay did not take the payment. You can try again.")
        .assert_see("data-razorpay-pay");

    let refunded = razorpay.add_payment(Some(&ours), payment.amount, "INR", "refunded");
    shopper
        .return_signed(&payment, &refunded)
        .await
        .assert_redirect_contains("/razorpay/checkout/");
    assert_eq!(last_outcome(&payment).await?, "ignored_mismatch");

    assert_unpaid(&order, &payment).await?;

    Ok(())
}

#[laravel::test(app = enabled)]
async fn a_payment_that_already_paid_an_order_pays_nothing_else(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "499.00").await?;
    let (shopper, _, order, payment) = order_with(&app, &product).await?;
    let payment = reload(&payment).await?;
    let paid = razorpay.pay(payment.razorpay_order_id.as_deref().unwrap());

    // An order the built-in method paid before the plugin took over holds the payment id.
    let earlier = Order::query().filter(Order::id.ne(order.id)).first().await?;
    let earlier_order_id = match earlier {
        Some(earlier) => earlier.id,
        None => {
            let shopper = Shopper::new(&app);
            shopper.checkout_with(&product, "cashondelivery").await?;
            shopper.place_order().await?;
            Order::query().filter(Order::id.ne(order.id)).first().await?.unwrap().id
        }
    };
    create!(OrderTransaction {
        transaction_id: paid.clone(),
        status: Some("captured".to_owned()),
        r#type: Some("razorpay".to_owned()),
        payment_method: Some("razorpay".to_owned()),
        amount: None,
        data: None,
        invoice_id: 0,
        order_id: earlier_order_id,
    })
    .await?;

    shopper
        .return_signed(&payment, &paid)
        .await
        .assert_redirect_contains("/razorpay/checkout/");
    assert_eq!(last_outcome(&payment).await?, "ignored_mismatch");
    assert_unpaid(&order, &payment).await?;

    Ok(())
}

#[laravel::test(app = enabled)]
async fn razorpay_out_of_reach_leaves_the_order_waiting_until_a_later_check(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "499.00").await?;
    let (shopper, page, order, payment) = order_with(&app, &product).await?;
    let payment = reload(&payment).await?;
    let paid = razorpay.pay(payment.razorpay_order_id.as_deref().unwrap());

    razorpay.set_unreachable(true);
    shopper
        .return_signed(&payment, &paid)
        .await
        .assert_redirect_contains("/razorpay/checkout/");
    assert_eq!(last_outcome(&payment).await?, "unknown");
    shopper
        .get(&page)
        .await
        .assert_ok()
        .assert_see("We could not confirm your payment yet.");
    assert_unpaid(&order, &payment).await?;

    razorpay.set_unreachable(false);
    shopper
        .get(&page)
        .await
        .assert_redirect_contains("/checkout/onepage/success");
    assert_settled(&order, &payment, &paid).await?;

    Ok(())
}

#[laravel::test(app = enabled)]
async fn a_second_captured_payment_of_a_paid_order_is_left_for_a_refund(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    let product = product(&app, "499.00").await?;
    let (shopper, _, order, payment) = order_with(&app, &product).await?;
    let payment = reload(&payment).await?;
    let ours = payment.razorpay_order_id.clone().unwrap();

    let first = razorpay.pay(&ours);
    let second = razorpay.pay(&ours);

    shopper
        .return_signed(&payment, &first)
        .await
        .assert_redirect_contains("/checkout/onepage/success");
    shopper
        .return_signed(&payment, &second)
        .await
        .assert_redirect_contains("/checkout/onepage/success");

    assert_settled(&order, &payment, &first).await?;
    assert_eq!(transactions_of(&order).await?.len(), 1);
    let comments: Vec<String> = OrderComment::query()
        .filter(OrderComment::order_id.eq(order.id))
        .get()
        .await?
        .into_iter()
        .map(|comment| comment.comment)
        .collect();
    assert!(
        comments
            .iter()
            .any(|comment| comment.contains(&second) && comment.contains("Refund")),
        "{comments:?}"
    );

    Ok(())
}

#[laravel::test(app = crate::support::with_panel_settings)]
async fn a_payment_is_never_checked_under_another_razorpay_account(app: Application) -> laravel::Result<()> {
    let razorpay = Razorpay::start();
    sell_in_inr().await?;
    crate::support::panel(&[
        ("test_client_id", crate::mock::KEY_ID),
        ("test_client_secret", crate::mock::KEY_SECRET),
    ])
    .await?;
    let product = product(&app, "499.00").await?;
    let (shopper, page, order, payment) = order_with(&app, &product).await?;
    let payment = reload(&payment).await?;
    let paid = razorpay.pay(payment.razorpay_order_id.as_deref().unwrap());

    // The shop switches to another Razorpay account while the order waits.
    crate::support::panel(&[
        ("test_client_id", "rzp_test_AnotherAccount"),
        ("test_client_secret", "another-account-secret"),
    ])
    .await?;
    let before = razorpay.requests().len();

    shopper
        .return_signed(&payment, &paid)
        .await
        .assert_redirect_contains("/razorpay/checkout/");
    assert_eq!(last_outcome(&payment).await?, "ignored_account");
    shopper
        .get(&page)
        .await
        .assert_ok()
        .assert_see("data-razorpay-state=\"error\"")
        .assert_see("Razorpay payments are unavailable right now.");
    assert_eq!(
        razorpay.requests().len(),
        before,
        "nothing is asked with the other account's key"
    );
    assert_unpaid(&order, &payment).await?;

    Ok(())
}
