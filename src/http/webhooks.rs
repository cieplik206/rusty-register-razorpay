//! `POST /razorpay/webhook`: Razorpay's `payment.captured`, `payment.authorized`,
//! `payment.failed` and `order.paid` events, outside CSRF protection. The signature over the raw
//! body is checked with `RAZORPAY_WEBHOOK_SECRET`; the event only names the payment, which is read
//! again from Razorpay's API with the plugin's key before anything is settled. A delivery Razorpay
//! repeats (the same `X-Razorpay-Event-Id`) changes nothing.

use laravel::prelude::*;
use serde_json::Value;

use crate::client::verifies;
use crate::config::{RazorpayConfig, Settings};
use crate::models::{RazorpayEvent, RazorpayPayment};
use crate::payments::{Source, apply, client_for, record_event, truncate};

/// The events that can tell about an order's payment.
const EVENTS: [&str; 4] = ["payment.captured", "payment.authorized", "payment.failed", "order.paid"];

pub async fn store(request: Request) -> laravel::Result<Response> {
    let Some(secret) = RazorpayConfig::current().webhook_secret() else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };

    let body = request.content().map(|body| body.to_vec()).unwrap_or_default();
    let signature = request.header("X-Razorpay-Signature").unwrap_or_default();

    if !verifies(&secret, &body, signature) {
        tracing::warn!("razorpay: a webhook with a bad signature was refused");
        return Ok(StatusCode::UNAUTHORIZED.into_response());
    }

    let Ok(event) = serde_json::from_slice::<Value>(&body) else {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    };

    let name = event["event"].as_str().unwrap_or_default();
    let event_id = request
        .header("X-Razorpay-Event-Id")
        .map(|id| truncate(id, 64))
        .filter(|id| !id.is_empty());

    if !EVENTS.contains(&name) {
        tracing::info!(event = name, "razorpay: webhook event ignored");
        return Ok(StatusCode::OK.into_response());
    }

    if let Some(event_id) = &event_id
        && RazorpayEvent::query()
            .filter(RazorpayEvent::event_id.eq(event_id.as_str()))
            .exists()
            .await?
    {
        return Ok(StatusCode::OK.into_response());
    }

    let entity = &event["payload"]["payment"]["entity"];
    let payment_id = entity["id"].as_str().unwrap_or_default();
    let order_id = entity["order_id"]
        .as_str()
        .or_else(|| event["payload"]["order"]["entity"]["id"].as_str())
        .unwrap_or_default();

    if payment_id.is_empty() || order_id.is_empty() {
        return Ok(StatusCode::OK.into_response());
    }

    let Some(payment) = RazorpayPayment::query()
        .filter(RazorpayPayment::razorpay_order_id.eq(order_id))
        .first()
        .await?
    else {
        tracing::info!(event = name, "razorpay: webhook of an order the plugin does not know");
        return Ok(StatusCode::OK.into_response());
    };

    let settings = Settings::load().await?;

    let Some(client) = client_for(&payment, &settings) else {
        record_event(&payment, "webhook", event_id.as_deref(), None, "ignored_account").await?;
        return Ok(StatusCode::OK.into_response());
    };

    let operator = match client.payment(payment_id).await {
        Ok(operator) => operator,
        Err(error) => {
            tracing::warn!(order_id = payment.order_id, %error, "razorpay: the webhook's payment is unavailable");
            // Not marked with the event id: Razorpay delivers it again and it is tried again.
            record_event(&payment, "webhook", None, None, "unknown").await?;
            return Ok(StatusCode::SERVICE_UNAVAILABLE.into_response());
        }
    };

    let applied = apply(payment.id, &operator, None, Source::Webhook).await?;

    if let Err(error) = record_event(
        &payment,
        "webhook",
        event_id.as_deref(),
        Some(&operator),
        applied.as_str(),
    )
    .await
    {
        // A concurrent delivery of the same event recorded it first; the settlement is shared.
        let recorded = match &event_id {
            Some(event_id) => {
                RazorpayEvent::query()
                    .filter(RazorpayEvent::event_id.eq(event_id.as_str()))
                    .exists()
                    .await?
            }
            None => false,
        };

        if !recorded {
            return Err(error);
        }
    }

    Ok(StatusCode::OK.into_response())
}
