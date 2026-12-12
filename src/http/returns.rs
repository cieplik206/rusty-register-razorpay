//! `POST /razorpay/return/{reference}`: what Razorpay's checkout window hands back once the shopper
//! paid. The return proves nothing by itself: the signature must bind the payment to the order's
//! own Razorpay order under the key secret, and Razorpay's API, asked with the plugin's key, must
//! report the payment captured for exactly that order, amount and currency.

use laravel::prelude::*;

use super::{payment_of, to_payment_page, to_success};
use crate::client::verifies_payment;
use crate::config::Settings;
use crate::payments::{Applied, Assessment, Source, apply, client_for, record_event};

#[laravel::input]
#[validate(anyone)]
pub struct Returned {
    #[validate(max_length(64))]
    pub razorpay_payment_id: Option<String>,
    #[validate(max_length(64))]
    pub razorpay_order_id: Option<String>,
    #[validate(max_length(128))]
    pub razorpay_signature: Option<String>,
}

pub async fn store(
    Params(reference): Params<String>,
    session: Session,
    Valid(input): Valid<Returned>,
) -> laravel::Result<Response> {
    let payment = payment_of(&reference).await?;

    // A paid order's return of its own payment, sent again, has nothing left to do; another
    // payment returned for it is checked, and left for a refund when Razorpay captured it.
    if payment.is_paid()
        && (input.razorpay_payment_id.is_none() || input.razorpay_payment_id == payment.paid_payment_id)
    {
        return to_success(&session, &payment);
    }

    let (Some(payment_id), Some(order_id), Some(signature)) = (
        input.razorpay_payment_id.filter(|value| !value.is_empty()),
        input.razorpay_order_id.filter(|value| !value.is_empty()),
        input.razorpay_signature.filter(|value| !value.is_empty()),
    ) else {
        record_event(&payment, "return", None, None, "incomplete").await?;
        return to_payment_page(&session, &payment, "app.response.something-went-wrong");
    };

    if payment.razorpay_order_id.as_deref() != Some(order_id.as_str()) {
        record_event(&payment, "return", None, None, "ignored_other_order").await?;
        return to_payment_page(&session, &payment, "app.response.something-went-wrong");
    }

    let settings = Settings::load().await?;

    let Some(client) = client_for(&payment, &settings) else {
        record_event(&payment, "return", None, None, "ignored_account").await?;
        return to_payment_page(&session, &payment, "app.checkout.unavailable");
    };

    let key_secret = settings
        .credentials
        .as_ref()
        .map(|credentials| credentials.key_secret.as_str())
        .unwrap_or_default();

    if !verifies_payment(key_secret, &order_id, &payment_id, &signature) {
        tracing::warn!(
            order_id = payment.order_id,
            "razorpay: a return with a bad signature was refused"
        );
        record_event(&payment, "return", None, None, "bad_signature").await?;
        return to_payment_page(&session, &payment, "app.response.something-went-wrong");
    }

    let operator = match client.payment(&payment_id).await {
        Ok(operator) => operator,
        Err(error) => {
            tracing::warn!(order_id = payment.order_id, %error, "razorpay: the returned payment is unavailable");
            record_event(&payment, "return", None, None, "unknown").await?;
            return to_payment_page(&session, &payment, "app.response.not-confirmed");
        }
    };

    let applied = apply(payment.id, &operator, Some(&signature), Source::Return).await?;
    record_event(&payment, "return", None, Some(&operator), applied.as_str()).await?;

    match applied {
        applied if applied.is_paid() => to_success(&session, &payment),
        Applied::Refused(Assessment::Pending) => Ok(Redirect::to(route!(super::checkout::show, reference.as_str())?)
            .status(303)
            .into_response()),
        Applied::Refused(Assessment::Failed) => to_payment_page(&session, &payment, "app.response.payment.failed"),
        _ => to_payment_page(&session, &payment, "app.response.something-went-wrong"),
    }
}
