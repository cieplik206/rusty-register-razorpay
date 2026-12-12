//! Razorpay's REST API (`https://api.razorpay.com/v1`) as the plugin uses it: orders, payments and
//! the two signatures Razorpay hands back.
//!
//! Every request authenticates with HTTP basic auth, the key id as the user and the key secret as
//! the password. Checkout's `razorpay_signature` is the hex HMAC-SHA256 of
//! `{razorpay_order_id}|{razorpay_payment_id}` under the key secret; a webhook's
//! `X-Razorpay-Signature` is the hex HMAC-SHA256 of the raw body under the webhook's own secret.

use hmac::{Hmac, KeyInit, Mac};
use laravel::http::client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha256;

use crate::config::{Credentials, RazorpayConfig};

/// What `POST /v1/orders` creates.
#[derive(Clone, Debug, Serialize)]
pub struct NewOrder {
    /// The amount in paise.
    pub amount: i64,
    pub currency: String,
    /// The plugin's own receipt for the order, unique per order, at most 40 characters.
    pub receipt: String,
    /// Captures the payment as soon as it is authorized, as the built-in method asked.
    pub payment_capture: u8,
    pub notes: Value,
}

/// A Razorpay order.
#[derive(Clone, Debug, Deserialize)]
pub struct RazorpayOrder {
    pub id: String,
    pub amount: i64,
    pub currency: String,
    #[serde(default)]
    pub receipt: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    /// An object, or `[]` when the order has no notes.
    #[serde(default)]
    pub notes: Value,
}

impl RazorpayOrder {
    /// A note the plugin put on the order.
    pub fn note(&self, name: &str) -> Option<&str> {
        self.notes.get(name).and_then(Value::as_str)
    }
}

/// A Razorpay payment, as `GET /v1/payments/{id}` reports it.
#[derive(Clone, Debug, Deserialize)]
pub struct RazorpayPayment {
    pub id: String,
    pub amount: i64,
    pub currency: String,
    /// `created`, `authorized`, `captured`, `refunded` or `failed`.
    pub status: String,
    #[serde(default)]
    pub order_id: Option<String>,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub captured: Option<bool>,
    #[serde(default)]
    pub error_description: Option<String>,
}

/// A list Razorpay answers with.
#[derive(Clone, Debug, Deserialize)]
struct Collection<T> {
    #[serde(default = "Vec::new")]
    items: Vec<T>,
}

/// Why a request to Razorpay gave no answer the plugin can use.
#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    /// Razorpay refused the request itself; sending it again cannot succeed.
    #[error("Razorpay refused the request with HTTP {status} ({code}).")]
    Refused { status: u16, code: String },
    /// No answer, or one that says nothing about the request: it may have been carried out.
    #[error("Razorpay's answer is unknown: {0}")]
    Uncertain(String),
}

impl ApiError {
    pub fn is_uncertain(&self) -> bool {
        matches!(self, Self::Uncertain(_))
    }
}

/// A client acting for one Razorpay account.
pub struct Razorpay {
    base: String,
    timeout: std::time::Duration,
    credentials: Credentials,
}

impl Razorpay {
    pub fn new(config: &RazorpayConfig, credentials: Credentials) -> Self {
        Self {
            base: config.api_base(),
            timeout: config.timeout.into(),
            credentials,
        }
    }

    pub fn key_id(&self) -> &str {
        &self.credentials.key_id
    }

    /// `POST /v1/orders`.
    pub async fn create_order(&self, order: &NewOrder) -> Result<RazorpayOrder, ApiError> {
        let body = serde_json::to_value(order).map_err(|error| ApiError::Uncertain(error.to_string()))?;
        let response = self.authorized(client::post(self.url("/orders"))).json(body).await;

        let created: RazorpayOrder = decode(response)?;

        if created.id.is_empty() {
            return Err(ApiError::Uncertain("the answer names no order".into()));
        }

        Ok(created)
    }

    /// `GET /v1/orders?receipt=..`: the orders created under the receipt, to find one whose
    /// creation's answer was lost.
    pub async fn orders_with_receipt(&self, receipt: &str) -> Result<Vec<RazorpayOrder>, ApiError> {
        let response = self
            .authorized(client::get(self.url("/orders")))
            .query([("receipt", receipt)])
            .await;

        let orders: Collection<RazorpayOrder> = decode(response)?;

        Ok(orders.items)
    }

    /// `GET /v1/payments/{id}`: the payment, when it is the one asked for.
    pub async fn payment(&self, payment_id: &str) -> Result<RazorpayPayment, ApiError> {
        let path = format!("/payments/{}", segment(payment_id));
        let response = self.authorized(client::get(self.url(&path))).await;
        let payment: RazorpayPayment = decode(response)?;

        if payment.id != payment_id {
            return Err(ApiError::Uncertain("the answer is of another payment".into()));
        }

        Ok(payment)
    }

    /// `GET /v1/orders/{id}/payments`: every payment made against the order.
    pub async fn order_payments(&self, order_id: &str) -> Result<Vec<RazorpayPayment>, ApiError> {
        let path = format!("/orders/{}/payments", segment(order_id));
        let response = self.authorized(client::get(self.url(&path))).await;
        let payments: Collection<RazorpayPayment> = decode(response)?;

        Ok(payments.items)
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    fn authorized(&self, request: client::PendingRequest) -> client::PendingRequest {
        request
            .basic_auth(&self.credentials.key_id, &self.credentials.key_secret)
            .accept_json()
            .timeout(self.timeout)
    }
}

/// The hex HMAC-SHA256 of the message under the key.
pub fn sign(key: &str, message: &[u8]) -> String {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key.as_bytes()).expect("HMAC accepts keys of any length");
    mac.update(message);

    hex::encode(mac.finalize().into_bytes())
}

/// Whether `signature` is the hex HMAC-SHA256 of the message under the key, compared in constant
/// time.
pub fn verifies(key: &str, message: &[u8], signature: &str) -> bool {
    let Ok(given) = hex::decode(signature.trim()) else {
        return false;
    };
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key.as_bytes()).expect("HMAC accepts keys of any length");
    mac.update(message);

    mac.verify_slice(&given).is_ok()
}

/// Whether checkout's `razorpay_signature` binds the payment to the order under the key secret.
pub fn verifies_payment(key_secret: &str, order_id: &str, payment_id: &str, signature: &str) -> bool {
    verifies(key_secret, format!("{order_id}|{payment_id}").as_bytes(), signature)
}

fn decode<T: serde::de::DeserializeOwned>(response: Result<client::Response, client::Error>) -> Result<T, ApiError> {
    let response = response.map_err(|error| ApiError::Uncertain(error.to_string()))?;

    if response.successful() {
        return response.json().map_err(|error| ApiError::Uncertain(error.to_string()));
    }

    let status = response.status().as_u16();
    let code = response
        .json::<Value>()
        .ok()
        .and_then(|body| body["error"]["code"].as_str().map(str::to_owned))
        .unwrap_or_default();

    if response.server_error() || matches!(status, 408 | 409 | 429) {
        return Err(ApiError::Uncertain(format!("HTTP {status} {code}")));
    }

    Err(ApiError::Refused { status, code })
}

/// An id as a path segment, kept to the characters Razorpay's ids use (`pay_29QQoUBi66xm2f`).
pub fn segment(id: &str) -> String {
    id.chars()
        .filter(|character| character.is_ascii_alphanumeric() || *character == '_')
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_and_verifies_a_checkout_payment() {
        let signature = sign("plugin-test-secret", b"order_Plugin001|pay_Plugin001");

        assert_eq!(signature.len(), 64);
        assert!(verifies_payment(
            "plugin-test-secret",
            "order_Plugin001",
            "pay_Plugin001",
            &signature
        ));
        assert!(!verifies_payment(
            "plugin-test-secret",
            "order_Plugin002",
            "pay_Plugin001",
            &signature
        ));
        assert!(!verifies_payment(
            "another-secret",
            "order_Plugin001",
            "pay_Plugin001",
            &signature
        ));
        assert!(!verifies_payment(
            "plugin-test-secret",
            "order_Plugin001",
            "pay_Plugin001",
            "not hex"
        ));
    }

    #[test]
    fn signs_as_hmac_sha256_does() {
        // RFC 4231, test case 2.
        assert_eq!(
            sign("Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn keeps_ids_to_their_characters() {
        assert_eq!(segment("pay_29QQoUBi66xm2f"), "pay_29QQoUBi66xm2f");
        assert_eq!(segment("../x?y=1"), "xy1");
    }

    #[test]
    fn reads_an_order_with_empty_notes() {
        let order: RazorpayOrder = serde_json::from_value(serde_json::json!({
            "id": "order_Plugin001",
            "entity": "order",
            "amount": 1999,
            "currency": "INR",
            "receipt": "rr7-abc",
            "status": "created",
            "notes": [],
        }))
        .unwrap();

        assert_eq!(order.note("reference"), None);
        assert_eq!(order.amount, 1999);
    }
}
