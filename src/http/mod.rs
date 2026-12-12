//! The shopper's payment page, return and cancellation under `/razorpay`, and Razorpay's webhook.

pub mod checkout;
pub mod failures;
pub mod returns;
pub mod webhooks;

use laravel::http::middleware::{PreventRequestForgery, Throttle};
use laravel::prelude::*;
use rusty_register::http::middleware::shop::shop;

use crate::models::RazorpayPayment;

/// The session key of the message the payment page shows next.
pub const MESSAGE: &str = "razorpay_message";

/// The plugin's routes, on the storefront's `shop` middleware; the webhook outside CSRF protection.
pub fn routes(route: &mut Router) {
    route.middleware(shop).group(|route| {
        route.get("/razorpay/checkout/{reference}", checkout::show);
        route
            .post("/razorpay/return/{reference}", returns::store)
            .middleware(Throttle::per_minute(30).bucket("razorpay-returns"));
        route.get("/razorpay/fail/{reference}", failures::show);
    });

    route
        .post("/razorpay/webhook", webhooks::store)
        .without_middleware::<PreventRequestForgery>();
}

/// The payment a link names, or a 404.
async fn payment_of(reference: &str) -> laravel::Result<RazorpayPayment> {
    RazorpayPayment::query()
        .filter(RazorpayPayment::reference.eq(reference))
        .first()
        .await?
        .or_abort(404)
}

/// The storefront's order confirmation, which shows the order flashed to it.
fn to_success(session: &Session, payment: &RazorpayPayment) -> laravel::Result<Response> {
    session.flash("order_id", payment.order_id);

    Ok(rusty_register::support::routes::redirect("shop.checkout.onepage.success")?.into_response())
}

/// Back to the payment page, which shows the message instead of opening Razorpay's window.
fn to_payment_page(session: &Session, payment: &RazorpayPayment, message: &str) -> laravel::Result<Response> {
    session.flash(MESSAGE, message);

    Ok(Redirect::to(route!(checkout::show, payment.reference.as_str())?)
        .status(303)
        .into_response())
}
