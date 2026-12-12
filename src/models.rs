//! The plugin's records: the Razorpay payment of an order, and what the plugin heard about it.
//!
//! Three states stay apart: the order's status belongs to the core (`pending_payment`, then
//! `processing`), the payment's state says whether the order is paid, and each event keeps what
//! one return, webhook or check reported and what the plugin made of it.

use laravel::model::model;
use laravel::time::Timestamp;

/// The payment of one order through Razorpay.
#[model(table = "razorpay_payments")]
pub struct RazorpayPayment {
    pub id: i64,
    pub order_id: i32,
    /// The reference in the shopper's payment links, `{order id}-{uuid}`.
    pub reference: String,
    /// The receipt the Razorpay order is created under, unique per order.
    pub receipt: String,
    /// The amount in paise.
    pub amount: i64,
    pub currency: String,
    #[default]
    pub state: String,
    /// The key id of the account the Razorpay order was created under.
    pub key_id: Option<String>,
    pub razorpay_order_id: Option<String>,
    /// The request that is creating the Razorpay order, and since when.
    pub order_claim: Option<String>,
    pub order_claimed_at: Option<Timestamp>,
    /// How many times the plugin asked Razorpay to create the order.
    #[default]
    pub order_requests: i32,
    pub paid_payment_id: Option<String>,
    pub paid_at: Option<Timestamp>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

impl RazorpayPayment {
    pub const AWAITING: &str = "awaiting";
    pub const PAID: &str = "paid";

    pub fn is_paid(&self) -> bool {
        self.state == Self::PAID
    }

    pub fn order_key(&self) -> laravel::Result<u32> {
        u32::try_from(self.order_id).map_err(|_| laravel::Error::msg("The order id is out of range."))
    }
}

/// One return, webhook, check or cancellation, and its outcome.
#[model(table = "razorpay_events")]
pub struct RazorpayEvent {
    pub id: i64,
    pub payment_id: Option<i64>,
    pub order_id: Option<i32>,
    /// `return`, `webhook`, `check` or `cancel`.
    pub source: String,
    /// Razorpay's `X-Razorpay-Event-Id` of a webhook delivery.
    pub event_id: Option<String>,
    pub razorpay_order_id: Option<String>,
    pub razorpay_payment_id: Option<String>,
    /// The payment's status at Razorpay, when it was read.
    pub status: Option<String>,
    pub outcome: String,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}
