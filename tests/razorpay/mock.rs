//! A stand-in for Razorpay's REST API behind the framework's HTTP fake: the plugin's client sends
//! its requests as it would to Razorpay, and every request to any other host fails. It checks the
//! basic auth of each request, keeps orders and payments, lets a test play the shopper (pay,
//! fail, authorize) and lose an answer on the way back. The keys are fictitious.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use base64::Engine;
use laravel::http::Method;
use laravel::http::client::{self, FakeHandler, HttpFake, Request};
use rusty_register_razorpay::client::sign;
use serde_json::{Value, json};

/// The fictitious test-mode key pair the storefront is configured with.
pub const KEY_ID: &str = "rzp_test_PluginSuiteKey";
pub const KEY_SECRET: &str = "plugin-suite-key-secret";
/// The fictitious secret of the webhook.
pub const WEBHOOK_SECRET: &str = "plugin-suite-webhook-secret";
/// Where the plugin is pointed instead of Razorpay.
pub const API_URL: &str = "https://api.razorpay.test/v1";

#[derive(Clone, Debug)]
pub struct Order {
    pub id: String,
    pub amount: i64,
    pub currency: String,
    pub receipt: String,
    pub notes: Value,
}

#[derive(Clone, Debug)]
pub struct Payment {
    pub id: String,
    pub order_id: Option<String>,
    pub amount: i64,
    pub currency: String,
    pub status: String,
}

#[derive(Default)]
struct State {
    orders: Vec<Order>,
    payments: Vec<Payment>,
    /// The next order creation is carried out and its answer lost.
    lose_next_order: bool,
    /// Every request fails to connect, as when Razorpay is unreachable.
    unreachable: bool,
}

/// The fake Razorpay of one test; dropping it restores real requests.
pub struct Razorpay {
    state: Arc<Mutex<State>>,
    http: HttpFake,
}

impl Razorpay {
    /// Starts answering the application's requests to [`API_URL`]. Call it inside the test.
    pub fn start() -> Self {
        let state = Arc::new(Mutex::new(State::default()));
        let shared = Arc::clone(&state);

        let http = client::fake()
            .with(&format!("{API_URL}/*"), move |request: &Request| {
                answer(&shared, request)
            })
            .prevent_stray_requests();

        Self { state, http }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn orders(&self) -> Vec<Order> {
        self.state().orders.clone()
    }

    pub fn order(&self, id: &str) -> Order {
        self.orders()
            .into_iter()
            .find(|order| order.id == id)
            .expect("Razorpay holds the order")
    }

    pub fn payment(&self, id: &str) -> Payment {
        self.state()
            .payments
            .iter()
            .find(|payment| payment.id == id)
            .cloned()
            .expect("Razorpay holds the payment")
    }

    /// How many times the plugin asked Razorpay to create an order.
    pub fn order_creations(&self) -> usize {
        self.http
            .sent()
            .iter()
            .filter(|request| *request.method() == Method::POST && request.url().ends_with("/orders"))
            .count()
    }

    /// Every request the plugin sent, as `METHOD url`.
    pub fn requests(&self) -> Vec<String> {
        self.http
            .sent()
            .iter()
            .map(|request| format!("{} {}", request.method(), request.url()))
            .collect()
    }

    /// The shopper pays for the order in Razorpay's window; Razorpay captures the payment.
    pub fn pay(&self, order_id: &str) -> String {
        let order = self.order(order_id);
        self.add_payment(Some(order_id), order.amount, &order.currency, "captured")
    }

    /// A payment Razorpay holds, as a test describes it.
    pub fn add_payment(&self, order_id: Option<&str>, amount: i64, currency: &str, status: &str) -> String {
        let mut state = self.state();
        let id = format!("pay_Mock{:010}", state.payments.len() + 1);

        state.payments.push(Payment {
            id: id.clone(),
            order_id: order_id.map(str::to_owned),
            amount,
            currency: currency.to_owned(),
            status: status.to_owned(),
        });

        id
    }

    pub fn set_status(&self, payment_id: &str, status: &str) {
        if let Some(payment) = self
            .state()
            .payments
            .iter_mut()
            .find(|payment| payment.id == payment_id)
        {
            payment.status = status.to_owned();
        }
    }

    /// The next order is created and its answer never arrives.
    pub fn lose_next_order(&self) {
        self.state().lose_next_order = true;
    }

    pub fn set_unreachable(&self, unreachable: bool) {
        self.state().unreachable = unreachable;
    }

    /// Checkout's `razorpay_signature` of the payment, under the key secret.
    pub fn signature(order_id: &str, payment_id: &str) -> String {
        sign(KEY_SECRET, format!("{order_id}|{payment_id}").as_bytes())
    }

    /// A webhook delivery of the event about the payment: its body and `X-Razorpay-Signature`.
    pub fn webhook(&self, event: &str, payment_id: &str, secret: &str) -> (String, String) {
        let payment = self.payment(payment_id);
        let body = json!({
            "entity": "event",
            "account_id": "acc_PluginSuite",
            "event": event,
            "contains": ["payment"],
            "payload": { "payment": { "entity": entity(&payment) } },
            "created_at": 1_765_500_000,
        })
        .to_string();
        let signature = sign(secret, body.as_bytes());

        (body, signature)
    }
}

fn entity(payment: &Payment) -> Value {
    json!({
        "id": payment.id,
        "entity": "payment",
        "amount": payment.amount,
        "currency": payment.currency,
        "status": payment.status,
        "order_id": payment.order_id,
        "method": "upi",
        "captured": payment.status == "captured",
    })
}

fn error(status: u16, description: &str) -> FakeHandler {
    client::response()
        .status(status)
        .json(json!({ "error": { "code": "BAD_REQUEST_ERROR", "description": description } }))
        .into()
}

fn ok(body: Value) -> FakeHandler {
    client::response().json(body).into()
}

fn answer(state: &Mutex<State>, request: &Request) -> FakeHandler {
    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);

    if state.unreachable {
        return client::failed_connection();
    }

    let expected = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{KEY_ID}:{KEY_SECRET}"))
    );
    if request.header("authorization") != Some(expected.as_str()) {
        return error(401, "Authentication failed");
    }

    let url = request.url().trim_start_matches(API_URL).to_owned();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();

    match (request.method().clone(), segments.as_slice()) {
        (Method::POST, ["orders"]) => create_order(&mut state, &request.data()),
        (Method::GET, ["orders"]) => {
            let receipt = query
                .split('&')
                .filter_map(|pair| pair.split_once('='))
                .find(|(name, _)| *name == "receipt")
                .map(|(_, value)| value.to_owned())
                .unwrap_or_default();
            let items: Vec<Value> = state
                .orders
                .iter()
                .filter(|order| order.receipt == receipt)
                .map(order_entity)
                .collect();

            ok(json!({ "entity": "collection", "count": items.len(), "items": items }))
        }
        (Method::GET, ["orders", id, "payments"]) => {
            if !state.orders.iter().any(|order| order.id == *id) {
                return error(400, "The id provided does not exist");
            }
            let items: Vec<Value> = state
                .payments
                .iter()
                .filter(|payment| payment.order_id.as_deref() == Some(*id))
                .map(entity)
                .collect();

            ok(json!({ "entity": "collection", "count": items.len(), "items": items }))
        }
        (Method::GET, ["payments", id]) => match state.payments.iter().find(|payment| payment.id == *id) {
            Some(payment) => ok(entity(payment)),
            None => error(400, "The id provided does not exist"),
        },
        _ => error(404, "The requested URL was not found on the server."),
    }
}

fn order_entity(order: &Order) -> Value {
    json!({
        "id": order.id,
        "entity": "order",
        "amount": order.amount,
        "currency": order.currency,
        "receipt": order.receipt,
        "status": "created",
        "notes": order.notes,
    })
}

fn create_order(state: &mut State, data: &Value) -> FakeHandler {
    let amount = data["amount"].as_i64().unwrap_or_default();
    let currency = data["currency"].as_str().unwrap_or_default().to_owned();
    let receipt = data["receipt"].as_str().unwrap_or_default().to_owned();

    if amount < 100 || currency != "INR" || receipt.is_empty() || receipt.len() > 40 {
        return error(400, "The request is invalid");
    }

    let order = Order {
        id: format!("order_Mock{:010}", state.orders.len() + 1),
        amount,
        currency,
        receipt,
        notes: data["notes"].clone(),
    };
    state.orders.push(order.clone());

    if std::mem::take(&mut state.lose_next_order) {
        return client::failed_connection();
    }

    ok(order_entity(&order))
}
