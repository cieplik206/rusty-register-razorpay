//! `GET /razorpay/checkout/{reference}`: the stable page checkout sends the shopper to. It looks
//! for a payment Razorpay already captured, creates the order's one Razorpay order when it has
//! none, and opens Razorpay's checkout window for it.

use laravel::prelude::*;
use rusty_register::models::sales::Order;
use serde_json::{Value, json};

use super::{MESSAGE, failures, payment_of, returns, to_success};
use crate::config::Settings;
use crate::gateway;
use crate::lang;
use crate::models::RazorpayPayment;
use crate::money::amount_text;
use crate::payments::{Checked, Prepared, check, prepare};

/// Razorpay's Standard Checkout script.
pub const CHECKOUT_SCRIPT: &str = "https://checkout.razorpay.com/v1/checkout.js";

pub async fn show(Params(reference): Params<String>, session: Session) -> laravel::Result<Response> {
    let payment = payment_of(&reference).await?;

    if payment.is_paid() {
        return to_success(&session, &payment);
    }

    let order = Order::find_or_fail(payment.order_key()?).await?;
    let message = session.get::<String>(MESSAGE).map(|key| lang::get(&key));

    if matches!(
        order.status.as_deref(),
        Some(Order::STATUS_CANCELED | Order::STATUS_CLOSED | Order::STATUS_FRAUD)
    ) {
        return page(
            &payment,
            &order,
            "error",
            Some(lang::get("app.checkout.not-payable")),
            None,
        );
    }

    let settings = Settings::load().await?;

    if payment.razorpay_order_id.is_some() {
        match check(&payment, &settings).await? {
            Checked::Paid => return to_success(&session, &payment),
            Checked::Pending => return page(&payment, &order, "waiting", message, None),
            Checked::Unpaid | Checked::Unknown => {}
        }
    }

    match prepare(payment.id, &settings).await? {
        Prepared::Ready(payment) => {
            let options = options(&payment, &order, &settings).await?;
            page(&payment, &order, "pay", message, Some(options))
        }
        Prepared::Paid => to_success(&session, &payment),
        Prepared::Busy => page(&payment, &order, "preparing", message, None),
        Prepared::Unavailable => page(
            &payment,
            &order,
            "error",
            Some(lang::get("app.checkout.unavailable")),
            None,
        ),
        Prepared::Failed => page(
            &payment,
            &order,
            "error",
            Some(lang::get("app.response.something-went-wrong")),
            None,
        ),
    }
}

/// What Razorpay's checkout window is opened with: the key id, never the secret.
async fn options(payment: &RazorpayPayment, order: &Order, settings: &Settings) -> laravel::Result<Value> {
    let billing = order.billing_address().first().await?;
    let name = billing
        .as_ref()
        .map(|address| {
            format!("{} {}", address.first_name, address.last_name)
                .trim()
                .to_owned()
        })
        .filter(|name| !name.is_empty());

    Ok(json!({
        "key": settings.credentials.as_ref().map(|credentials| credentials.key_id.clone()),
        "amount": payment.amount,
        "currency": payment.currency,
        "name": settings.merchant_name,
        "description": settings.merchant_description.clone().unwrap_or_else(|| {
            lang::get_with("app.order-description", &[("order", &order.increment_id)])
        }),
        "image": gateway::image(settings).await?,
        "order_id": payment.razorpay_order_id,
        "prefill": {
            "name": name,
            "email": billing.as_ref().and_then(|address| address.email.clone()).or_else(|| order.customer_email.clone()),
            "contact": billing.as_ref().and_then(|address| address.phone.clone()),
        },
        "notes": { "reference": payment.reference },
        "theme": { "color": settings.theme_color },
    }))
}

fn page(
    payment: &RazorpayPayment,
    order: &Order,
    state: &str,
    message: Option<String>,
    options: Option<Value>,
) -> laravel::Result<Response> {
    let amount = amount_text(payment.amount);

    Ok(view(
        "razorpay::checkout",
        json!({
            "state": state,
            "lang": lang::all(),
            "locale": lang::locale(),
            "heading": lang::get_with("app.checkout.heading", &[("order", &order.increment_id)]),
            "amount": amount,
            "pay_label": lang::get_with("app.checkout.pay", &[("amount", &amount)]),
            "auto_open": message.is_none(),
            "message": message,
            "script": CHECKOUT_SCRIPT,
            "options": options,
            "return_url": route!(returns::store, payment.reference.as_str())?,
            "fail_url": route!(failures::show, payment.reference.as_str())?,
            "check_url": route!(show, payment.reference.as_str())?,
            "cart_url": rusty_register::support::routes::url("shop.checkout.cart.index", vec![])?,
        }),
    )
    .into_response())
}
