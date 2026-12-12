//! The life of an order's Razorpay payment: opened in the transaction that places the order,
//! given its one Razorpay order when the shopper first opens the payment page, and settled once,
//! whichever of the shopper's return, a webhook or a later visit first finds a captured payment.
//!
//! No request to Razorpay is ever sent inside a database transaction. Every write that decides an
//! outcome runs under a lock of the payment row, taken before the lock of the order, so concurrent
//! returns, webhooks and page loads line up.

use laravel::db;
use laravel::model::{create, update};
use laravel::prelude::*;
use rusty_register::models::sales::{Invoice, Order, OrderPayment, OrderTransaction};
use serde_json::{Value, json};

use crate::client::{ApiError, NewOrder, Razorpay, RazorpayOrder, RazorpayPayment as OperatorPayment};
use crate::config::{Credentials, RazorpayConfig, Settings};
use crate::gateway::CODE;
use crate::http::checkout;
use crate::lang;
use crate::models::{RazorpayEvent, RazorpayPayment};
use crate::money::{CURRENCY, MINIMUM_AMOUNT, minor_units};
use crate::sales::{add_comment, invoice};

/// How long one request may hold the right to create the Razorpay order before another request
/// takes it over.
pub const ORDER_CLAIM_SECONDS: i64 = 30;

/// The order's Razorpay payment, opened in the transaction that places the order: its amount in
/// paise, and the order awaiting it. Returns the stable local page the shopper pays on; asking
/// again for the same order gives the same page.
pub async fn open(order: &Order) -> laravel::Result<String> {
    let existing = RazorpayPayment::query()
        .filter(RazorpayPayment::order_id.eq(order_key(order.id)?))
        .first()
        .await?;

    let payment = match existing {
        Some(payment) => payment,
        None => {
            if !order
                .order_currency_code
                .as_deref()
                .is_some_and(|currency| currency.eq_ignore_ascii_case(CURRENCY))
            {
                return Err(laravel::Error::msg(lang::get_with(
                    "app.response.supported-currency-error",
                    &[
                        ("currency", order.order_currency_code.as_deref().unwrap_or_default()),
                        ("supportedCurrencies", CURRENCY),
                    ],
                )));
            }

            let amount = order
                .grand_total
                .as_ref()
                .and_then(minor_units)
                .filter(|amount| *amount >= MINIMUM_AMOUNT)
                .ok_or_else(|| laravel::Error::msg("The order has no amount Razorpay can take."))?;

            let reference = format!("{}-{}", order.id, laravel::str::uuid().simple());
            let receipt_suffix = laravel::str::uuid().simple().to_string();
            let receipt = format!("rr{}-{}", order.id, &receipt_suffix[..12]);

            let payment = create!(RazorpayPayment {
                order_id: order_key(order.id)?,
                reference,
                receipt,
                amount,
                currency: CURRENCY.to_owned(),
                state: RazorpayPayment::AWAITING.to_owned(),
                key_id: None,
                razorpay_order_id: None,
                order_claim: None,
                order_claimed_at: None,
                order_requests: 0,
                paid_payment_id: None,
                paid_at: None,
            })
            .await?;

            update!(Order::query().filter(Order::id.eq(order.id)) {
                status: Order::STATUS_PENDING_PAYMENT.to_owned(),
            })
            .await?;

            tracing::info!(
                order_id = order.id,
                payment = payment.id,
                amount,
                "razorpay: payment opened"
            );

            payment
        }
    };

    route!(checkout::show, payment.reference.as_str())
}

/// The payment's Razorpay order, as the payment page needs it.
#[derive(Debug)]
pub enum Prepared {
    /// The Razorpay order the shopper pays in checkout.
    Ready(Box<RazorpayPayment>),
    /// The order is paid already.
    Paid,
    /// Another request is creating the Razorpay order right now.
    Busy,
    /// The method is off, its keys are missing, or the order was created under another account.
    Unavailable,
    /// Razorpay refused the order, or its answer was lost; loading the page again retries.
    Failed,
}

enum Claim {
    Ready(RazorpayPayment),
    Paid,
    Busy,
    AccountChanged,
    Send {
        payment: RazorpayPayment,
        token: String,
        earlier_requests: i32,
    },
}

/// The payment's one Razorpay order: the one it has, else created now. The right to create it is
/// claimed under the payment's lock and the request goes out after the lock is released. A request
/// that follows one whose answer was lost first looks the order up by its receipt, so retries and
/// concurrent page loads end on the same Razorpay order.
pub async fn prepare(payment_id: i64, settings: &Settings) -> laravel::Result<Prepared> {
    let Some(credentials) = settings.credentials.clone().filter(|_| settings.enabled) else {
        return Ok(Prepared::Unavailable);
    };

    let (payment, token, earlier_requests) = match claim_order(payment_id, &credentials).await? {
        Claim::Ready(payment) => return Ok(Prepared::Ready(Box::new(payment))),
        Claim::Paid => return Ok(Prepared::Paid),
        Claim::Busy => return Ok(Prepared::Busy),
        Claim::AccountChanged => return Ok(Prepared::Unavailable),
        Claim::Send {
            payment,
            token,
            earlier_requests,
        } => (payment, token, earlier_requests),
    };

    let client = Razorpay::new(&RazorpayConfig::current(), credentials);

    let found = if earlier_requests > 0 {
        match client.orders_with_receipt(&payment.receipt).await {
            Ok(orders) => orders.into_iter().find(|order| belongs_to(order, &payment)),
            Err(error) => {
                tracing::warn!(payment = payment.id, %error, "razorpay: orders of the receipt unavailable");
                release_claim(payment.id, &token).await?;
                return Ok(Prepared::Failed);
            }
        }
    } else {
        None
    };

    let answer = match found {
        Some(order) => {
            tracing::info!(payment = payment.id, razorpay_order_id = %order.id, "razorpay: found the order of a lost answer");
            Ok(order)
        }
        None => {
            let order = Order::find_or_fail(payment.order_key()?).await?;

            tracing::info!(
                order_id = payment.order_id,
                payment = payment.id,
                attempt = earlier_requests + 1,
                "razorpay: creating the Razorpay order"
            );

            client.create_order(&new_order(&payment, &order)).await
        }
    };

    record_order(payment.id, &token, client.key_id(), answer).await
}

/// What `POST /v1/orders` is asked for the payment.
fn new_order(payment: &RazorpayPayment, order: &Order) -> NewOrder {
    NewOrder {
        amount: payment.amount,
        currency: payment.currency.clone(),
        receipt: payment.receipt.clone(),
        payment_capture: 1,
        notes: json!({
            "reference": payment.reference,
            "order_id": order.id.to_string(),
            "order_increment_id": order.increment_id,
        }),
    }
}

/// A Razorpay order is the payment's when it carries its receipt, amount, currency and reference.
fn belongs_to(order: &RazorpayOrder, payment: &RazorpayPayment) -> bool {
    order_matches(
        order,
        &payment.receipt,
        payment.amount,
        &payment.currency,
        &payment.reference,
    )
}

fn order_matches(order: &RazorpayOrder, receipt: &str, amount: i64, currency: &str, reference: &str) -> bool {
    order.receipt.as_deref() == Some(receipt)
        && order.amount == amount
        && order.currency.eq_ignore_ascii_case(currency)
        && order.note("reference").is_none_or(|note| note == reference)
}

async fn claim_order(payment_id: i64, credentials: &Credentials) -> laravel::Result<Claim> {
    db::transaction(async |_| {
        let mut payment = lock_payment(payment_id).await?;

        if payment.is_paid() {
            return Ok(Claim::Paid);
        }

        if payment.razorpay_order_id.is_some() {
            if payment.key_id.as_deref() != Some(credentials.key_id.as_str()) {
                tracing::error!(
                    payment = payment.id,
                    "razorpay: the payment's order belongs to another Razorpay account than the configured key"
                );
                return Ok(Claim::AccountChanged);
            }

            return Ok(Claim::Ready(payment));
        }

        let cutoff: laravel::time::Timestamp = laravel::now().minus(ORDER_CLAIM_SECONDS.seconds()).into();

        if payment.order_claim.is_some() && payment.order_claimed_at.is_some_and(|claimed| claimed > cutoff) {
            return Ok(Claim::Busy);
        }

        let token = laravel::str::uuid().to_string();
        let earlier_requests = payment.order_requests;

        update!(payment {
            order_claim: Some(token.clone()),
            order_claimed_at: Some(laravel::now()),
            order_requests: earlier_requests + 1,
        })
        .await?;

        Ok(Claim::Send {
            payment,
            token,
            earlier_requests,
        })
    })
    .await
}

async fn record_order(
    payment_id: i64,
    token: &str,
    key_id: &str,
    answer: Result<RazorpayOrder, ApiError>,
) -> laravel::Result<Prepared> {
    db::transaction(async |_| {
        let mut payment = lock_payment(payment_id).await?;
        let ours = payment.order_claim.as_deref() == Some(token);

        let order = match answer {
            Ok(order) if belongs_to(&order, &payment) => order,
            Ok(order) => {
                tracing::error!(
                    payment = payment.id,
                    razorpay_order_id = %order.id,
                    "razorpay: the created order does not match the payment"
                );
                if ours {
                    update!(payment {
                        order_claim: None,
                        order_claimed_at: None
                    })
                    .await?;
                }
                return Ok(Prepared::Failed);
            }
            Err(error) => {
                tracing::warn!(payment = payment.id, %error, "razorpay: the order was not created");
                if ours {
                    update!(payment {
                        order_claim: None,
                        order_claimed_at: None
                    })
                    .await?;
                }
                return Ok(Prepared::Failed);
            }
        };

        if let Some(existing) = &payment.razorpay_order_id {
            if *existing != order.id {
                tracing::warn!(
                    payment = payment.id,
                    kept = %existing,
                    unused = %order.id,
                    "razorpay: a second order was created after a claim expired; the first is kept"
                );
            }
            return Ok(Prepared::Ready(Box::new(payment)));
        }

        update!(payment {
            razorpay_order_id: Some(order.id.clone()),
            key_id: Some(key_id.to_owned()),
            order_claim: None,
            order_claimed_at: None,
        })
        .await?;

        tracing::info!(
            order_id = payment.order_id,
            payment = payment.id,
            razorpay_order_id = %order.id,
            "razorpay: order created"
        );

        Ok(Prepared::Ready(Box::new(payment)))
    })
    .await
}

async fn release_claim(payment_id: i64, token: &str) -> laravel::Result<()> {
    db::transaction(async |_| {
        let mut payment = lock_payment(payment_id).await?;

        if payment.order_claim.as_deref() == Some(token) {
            update!(payment {
                order_claim: None,
                order_claimed_at: None
            })
            .await?;
        }

        Ok(())
    })
    .await
}

/// What Razorpay's own record of a payment says about the order's payment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Assessment {
    /// Money taken for exactly this order: its Razorpay order, amount and currency.
    Captured,
    /// Authorized, not captured yet; Razorpay captures it shortly.
    Pending,
    /// The attempt failed; the shopper may pay again.
    Failed,
    /// The payment is of another order, amount or currency, or no longer holds the money.
    Mismatch,
}

impl Assessment {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Captured => "captured",
            Self::Pending => "pending",
            Self::Failed => "failed",
            Self::Mismatch => "ignored_mismatch",
        }
    }
}

/// Checks the payment against the order's Razorpay order, amount and currency, and its status.
pub fn assess(payment: &RazorpayPayment, operator: &OperatorPayment) -> Assessment {
    assess_against(
        payment.razorpay_order_id.as_deref(),
        payment.amount,
        &payment.currency,
        operator,
    )
}

/// [`assess`] against the expected Razorpay order id, amount in paise and currency.
pub fn assess_against(
    razorpay_order_id: Option<&str>,
    amount: i64,
    currency: &str,
    operator: &OperatorPayment,
) -> Assessment {
    let same_order = razorpay_order_id.is_some() && operator.order_id.as_deref() == razorpay_order_id;

    if !same_order || operator.amount != amount || !operator.currency.eq_ignore_ascii_case(currency) {
        return Assessment::Mismatch;
    }

    match operator.status.as_str() {
        "captured" => Assessment::Captured,
        "created" | "authorized" => Assessment::Pending,
        "failed" => Assessment::Failed,
        _ => Assessment::Mismatch,
    }
}

/// What applying a payment did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    /// The order is paid by this payment now.
    Settled,
    /// The order was paid by this payment already.
    AlreadyPaid,
    /// The order was paid by another payment; this one is commented for a refund.
    SecondPayment,
    /// The payment was not captured for this order, or is used by another order.
    Refused(Assessment),
}

impl Applied {
    pub fn is_paid(self) -> bool {
        matches!(self, Self::Settled | Self::AlreadyPaid | Self::SecondPayment)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Settled => "settled",
            Self::AlreadyPaid => "already_paid",
            Self::SecondPayment => "second_payment",
            Self::Refused(assessment) => assessment.as_str(),
        }
    }
}

/// Where a payment was learned about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Return,
    Webhook,
    Check,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Return => "return",
            Self::Webhook => "webhook",
            Self::Check => "check",
        }
    }
}

/// Applies Razorpay's own record of a payment, read from its API with the plugin's key: a capture
/// of exactly this order settles it, once.
pub async fn apply(
    payment_id: i64,
    operator: &OperatorPayment,
    signature: Option<&str>,
    source: Source,
) -> laravel::Result<Applied> {
    db::transaction(async |_| {
        let payment = lock_payment(payment_id).await?;

        match assess(&payment, operator) {
            Assessment::Captured => settle(payment, operator, signature, source).await,
            other => Ok(Applied::Refused(other)),
        }
    })
    .await
}

/// Marks the order paid by the captured payment, once: the invoice of what is left to invoice,
/// the transaction of Razorpay's payment, and the order on to processing. A second captured
/// payment of a paid order, and a payment of a canceled order, are commented for a refund.
async fn settle(
    mut payment: RazorpayPayment,
    operator: &OperatorPayment,
    signature: Option<&str>,
    source: Source,
) -> laravel::Result<Applied> {
    let order = Order::query()
        .filter(Order::id.eq(payment.order_key()?))
        .lock_for_update()
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg("The order of the payment is gone."))?;

    if payment.is_paid() {
        if payment.paid_payment_id.as_deref() == Some(operator.id.as_str()) {
            return Ok(Applied::AlreadyPaid);
        }

        tracing::error!(
            order_id = order.id,
            razorpay_payment_id = %operator.id,
            paid_with = payment.paid_payment_id.as_deref().unwrap_or_default(),
            "razorpay: a second payment of a paid order was captured"
        );
        add_comment(
            &order,
            &lang::get_with("app.comment.second-payment", &[("payment", &operator.id)]),
        )
        .await?;

        return Ok(Applied::SecondPayment);
    }

    let used = OrderTransaction::query()
        .filter(OrderTransaction::transaction_id.eq(operator.id.as_str()))
        .exists()
        .await?
        || RazorpayPayment::query()
            .filter(RazorpayPayment::paid_payment_id.eq(operator.id.as_str()))
            .exists()
            .await?;

    if used {
        tracing::error!(
            order_id = order.id,
            razorpay_payment_id = %operator.id,
            "razorpay: the payment already paid another order"
        );
        return Ok(Applied::Refused(Assessment::Mismatch));
    }

    update!(payment {
        state: RazorpayPayment::PAID.to_owned(),
        paid_payment_id: Some(operator.id.clone()),
        paid_at: Some(laravel::now()),
    })
    .await?;

    record_on_order_payment(&order, &payment, operator).await?;

    if order.status.as_deref() == Some(Order::STATUS_CANCELED) {
        tracing::error!(
            order_id = order.id,
            razorpay_payment_id = %operator.id,
            "razorpay: a canceled order was paid"
        );
        add_comment(
            &order,
            &lang::get_with("app.comment.canceled-paid", &[("payment", &operator.id)]),
        )
        .await?;

        return Ok(Applied::Settled);
    }

    let invoice = if order.can_invoice().await? {
        Some(invoice(&order).await?)
    } else {
        Invoice::query()
            .filter(Invoice::order_id.eq(order.id))
            .order_by(Invoice::id.desc())
            .first()
            .await?
    };

    create!(OrderTransaction {
        transaction_id: operator.id.clone(),
        status: Some("captured".to_owned()),
        r#type: Some(CODE.to_owned()),
        amount: order.base_grand_total,
        payment_method: Some(CODE.to_owned()),
        data: Some(json!({
            "razorpay_order_id": payment.razorpay_order_id,
            "razorpay_payment_id": operator.id,
            "razorpay_signature": signature,
            "amount": operator.amount,
            "currency": operator.currency,
            "method": operator.method,
            "source": source.as_str(),
        })),
        invoice_id: invoice.map_or(0, |invoice| invoice.id),
        order_id: order.id,
    })
    .await?;

    let order = Order::find_or_fail(order.id).await?;

    if matches!(
        order.status.as_deref(),
        Some(Order::STATUS_PENDING | Order::STATUS_PENDING_PAYMENT)
    ) {
        update!(Order::query().filter(Order::id.eq(order.id)) {
            status: Order::STATUS_PROCESSING.to_owned(),
        })
        .await?;
    }

    add_comment(
        &order,
        &lang::get_with("app.comment.paid", &[("payment", &operator.id)]),
    )
    .await?;

    tracing::info!(
        order_id = order.id,
        razorpay_order_id = payment.razorpay_order_id.as_deref().unwrap_or_default(),
        razorpay_payment_id = %operator.id,
        amount = payment.amount,
        source = source.as_str(),
        "razorpay: order paid"
    );

    Ok(Applied::Settled)
}

/// The Razorpay ids on the order's payment, where the built-in method kept them.
async fn record_on_order_payment(
    order: &Order,
    payment: &RazorpayPayment,
    operator: &OperatorPayment,
) -> laravel::Result<()> {
    let Some(mut order_payment) = OrderPayment::query()
        .filter(OrderPayment::order_id.eq(order.id))
        .first()
        .await?
    else {
        return Ok(());
    };

    let mut additional = match order_payment.additional.take() {
        Some(Value::Object(additional)) => additional,
        _ => serde_json::Map::new(),
    };
    additional.insert("status".into(), json!(Invoice::STATUS_PAID));
    additional.insert("razorpay_order_id".into(), json!(payment.razorpay_order_id));
    additional.insert("razorpay_payment_id".into(), json!(operator.id));

    update!(order_payment {
        additional: Some(Value::Object(additional))
    })
    .await
}

/// What a look at the Razorpay order's payments found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checked {
    /// The order is paid.
    Paid,
    /// A payment is authorized and waits for its capture.
    Pending,
    /// Nothing is paid yet.
    Unpaid,
    /// Razorpay could not be asked.
    Unknown,
}

/// Asks Razorpay for the payments of the payment's Razorpay order and settles a captured one, for
/// a shopper who comes back after paying with the page closed, or whose return was lost.
pub async fn check(payment: &RazorpayPayment, settings: &Settings) -> laravel::Result<Checked> {
    if payment.is_paid() {
        return Ok(Checked::Paid);
    }

    let Some(razorpay_order_id) = payment.razorpay_order_id.clone() else {
        return Ok(Checked::Unpaid);
    };

    let Some(client) = client_for(payment, settings) else {
        return Ok(Checked::Unknown);
    };

    let operator_payments = match client.order_payments(&razorpay_order_id).await {
        Ok(payments) => payments,
        Err(error) => {
            tracing::warn!(payment = payment.id, %error, "razorpay: the order's payments are unavailable");
            return Ok(Checked::Unknown);
        }
    };

    let mut pending = false;

    for operator in &operator_payments {
        match assess(payment, operator) {
            Assessment::Captured => {
                let applied = apply(payment.id, operator, None, Source::Check).await?;
                record_event(payment, Source::Check.as_str(), None, Some(operator), applied.as_str()).await?;

                if applied.is_paid() {
                    return Ok(Checked::Paid);
                }
            }
            Assessment::Pending if operator.status == "authorized" => pending = true,
            _ => {}
        }
    }

    Ok(if pending { Checked::Pending } else { Checked::Unpaid })
}

/// A client for the account the payment's Razorpay order was created under, when the configured
/// key is still that account's.
pub fn client_for(payment: &RazorpayPayment, settings: &Settings) -> Option<Razorpay> {
    let credentials = settings.credentials.clone()?;

    if payment.key_id.as_deref() != Some(credentials.key_id.as_str()) {
        tracing::error!(
            payment = payment.id,
            "razorpay: the payment's order belongs to another Razorpay account than the configured key"
        );
        return None;
    }

    Some(Razorpay::new(&RazorpayConfig::current(), credentials))
}

/// Keeps what one return, webhook, check or cancellation reported, and the outcome.
pub async fn record_event(
    payment: &RazorpayPayment,
    source: &str,
    event_id: Option<&str>,
    operator: Option<&OperatorPayment>,
    outcome: &str,
) -> laravel::Result<()> {
    create!(RazorpayEvent {
        payment_id: Some(payment.id),
        order_id: Some(payment.order_id),
        source: source.to_owned(),
        event_id: event_id.map(|id| truncate(id, 64)),
        razorpay_order_id: payment.razorpay_order_id.clone(),
        razorpay_payment_id: operator.map(|operator| truncate(&operator.id, 40)),
        status: operator.map(|operator| truncate(&operator.status, 16)),
        outcome: outcome.to_owned(),
    })
    .await?;

    tracing::info!(
        order_id = payment.order_id,
        payment = payment.id,
        source,
        razorpay_payment_id = operator.map(|operator| operator.id.as_str()).unwrap_or_default(),
        status = operator.map(|operator| operator.status.as_str()).unwrap_or_default(),
        outcome,
        "razorpay: event"
    );

    Ok(())
}

pub fn truncate(text: &str, length: usize) -> String {
    text.chars().take(length).collect()
}

async fn lock_payment(id: i64) -> laravel::Result<RazorpayPayment> {
    RazorpayPayment::query()
        .filter(RazorpayPayment::id.eq(id))
        .lock_for_update()
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg("The Razorpay payment is gone."))
}

fn order_key(id: u32) -> laravel::Result<i32> {
    i32::try_from(id).map_err(|_| laravel::Error::msg("The order id is out of range."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn operator(status: &str, order_id: &str, amount: i64, currency: &str) -> OperatorPayment {
        OperatorPayment {
            id: "pay_Plugin001".into(),
            amount,
            currency: currency.into(),
            status: status.into(),
            order_id: Some(order_id.into()),
            method: Some("upi".into()),
            captured: Some(status == "captured"),
            error_description: None,
        }
    }

    fn assess(operator: &OperatorPayment) -> Assessment {
        assess_against(Some("order_Plugin001"), 1999, "INR", operator)
    }

    #[test]
    fn only_a_capture_of_this_order_amount_and_currency_settles() {
        assert_eq!(
            assess(&operator("captured", "order_Plugin001", 1999, "INR")),
            Assessment::Captured
        );
        assert_eq!(
            assess(&operator("authorized", "order_Plugin001", 1999, "INR")),
            Assessment::Pending
        );
        assert_eq!(
            assess(&operator("failed", "order_Plugin001", 1999, "INR")),
            Assessment::Failed
        );
        assert_eq!(
            assess(&operator("refunded", "order_Plugin001", 1999, "INR")),
            Assessment::Mismatch
        );
        assert_eq!(
            assess(&operator("captured", "order_Other", 1999, "INR")),
            Assessment::Mismatch
        );
        assert_eq!(
            assess(&operator("captured", "order_Plugin001", 1998, "INR")),
            Assessment::Mismatch
        );
        assert_eq!(
            assess(&operator("captured", "order_Plugin001", 1999, "USD")),
            Assessment::Mismatch
        );

        let mut orphan = operator("captured", "", 1999, "INR");
        orphan.order_id = None;
        assert_eq!(assess_against(None, 1999, "INR", &orphan), Assessment::Mismatch);
    }

    #[test]
    fn a_found_order_must_carry_the_receipt_amount_and_reference() {
        let order = |receipt: &str, amount: i64, reference: &str| RazorpayOrder {
            id: "order_Plugin001".into(),
            amount,
            currency: "INR".into(),
            receipt: Some(receipt.into()),
            status: Some("created".into()),
            notes: json!({ "reference": reference }),
        };
        let matches = |order: &RazorpayOrder| order_matches(order, "rr7-abcdef012345", 1999, "INR", "7-abc");

        assert!(matches(&order("rr7-abcdef012345", 1999, "7-abc")));
        assert!(!matches(&order("rr7-other", 1999, "7-abc")));
        assert!(!matches(&order("rr7-abcdef012345", 2000, "7-abc")));
        assert!(!matches(&order("rr7-abcdef012345", 1999, "8-def")));
    }
}
