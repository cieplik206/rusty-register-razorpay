//! The storefront the tests shop in: the core and this plugin only, a channel selling in rupees, a
//! simple product created through the admin catalog, and a guest who checks out through the
//! storefront's own checkout API.

use std::sync::Mutex;

use laravel::Application;
use laravel::db::{self, col};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use rusty_register::http::auth;
use rusty_register::models::core::{Channel, CoreConfig, Currency};
use rusty_register::models::product::Product;
use rusty_register::models::sales::{Invoice, Order, OrderTransaction};
use rusty_register::models::user::Admin;
use rusty_register::support::{core, routes};
use rusty_register_razorpay::RazorpayServiceProvider;
use rusty_register_razorpay::models::{RazorpayEvent, RazorpayPayment};
use serde_json::{Value, json};

use crate::mock::{API_URL, KEY_ID, KEY_SECRET, Razorpay, WEBHOOK_SECRET};
use crate::other_method::OtherMethodProvider;

/// The settings of a storefront paying through the fake Razorpay, with `envs` over them.
pub fn razorpay_envs(envs: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = vec![
        ("RAZORPAY_ENABLED".into(), "true".into()),
        ("RAZORPAY_SANDBOX".into(), "true".into()),
        ("RAZORPAY_API_URL".into(), API_URL.into()),
        ("RAZORPAY_KEY_ID".into(), KEY_ID.into()),
        ("RAZORPAY_KEY_SECRET".into(), KEY_SECRET.into()),
        ("RAZORPAY_WEBHOOK_SECRET".into(), WEBHOOK_SECRET.into()),
        ("RAZORPAY_MERCHANT_NAME".into(), "Plugin Test Shop".into()),
    ];

    for (name, value) in envs {
        all.retain(|(existing, _)| existing != name);
        if !value.is_empty() || !name.starts_with("RAZORPAY_") {
            all.push(((*name).into(), (*value).into()));
        }
    }

    all
}

fn storefront(envs: &[(&str, &str)]) -> Application {
    storefront_with(envs, false)
}

/// The storefront with the plugin, and with [`OtherMethodProvider`] when `other_method`: the core
/// itself ships no payment method.
fn storefront_with(envs: &[(&str, &str)], other_method: bool) -> Application {
    rusty_register::testing::configure()
        .with_providers(|providers| {
            providers.add(RazorpayServiceProvider);
            if other_method {
                providers.add(OtherMethodProvider);
            }
        })
        .with_envs(razorpay_envs(envs))
        .create()
}

/// Enabled, in test mode, with keys.
pub fn enabled() -> Application {
    storefront(&[])
}

/// Installed, not enabled.
pub fn disabled() -> Application {
    storefront(&[("RAZORPAY_ENABLED", "false")])
}

/// Enabled without keys in the environment, nor in the panel.
pub fn without_keys() -> Application {
    storefront(&[("RAZORPAY_KEY_ID", ""), ("RAZORPAY_KEY_SECRET", "")])
}

/// Enabled in live mode with a test key, which keeps it off.
pub fn live_with_a_test_key() -> Application {
    storefront(&[("RAZORPAY_SANDBOX", "false")])
}

/// Enabled with no keys in the environment: the panel's settings of the built-in method apply.
pub fn with_panel_settings() -> Application {
    storefront(&[
        ("RAZORPAY_KEY_ID", ""),
        ("RAZORPAY_KEY_SECRET", ""),
        ("RAZORPAY_SANDBOX", ""),
        ("RAZORPAY_MERCHANT_NAME", ""),
    ])
}

/// Enabled, beside another method the storefront takes.
pub fn enabled_beside_another_method() -> Application {
    storefront_with(&[], true)
}

/// Installed, not enabled, beside another method the storefront takes.
pub fn disabled_beside_another_method() -> Application {
    storefront_with(&[("RAZORPAY_ENABLED", "false")], true)
}

/// Enabled without a webhook secret.
pub fn without_webhook() -> Application {
    storefront(&[("RAZORPAY_WEBHOOK_SECRET", "")])
}

/// The storefront ready to sell: a channel in rupees (or `currency`).
pub async fn sell_in(currency_code: &str) -> laravel::Result<()> {
    let currency = match Currency::query()
        .filter(Currency::code.eq(currency_code))
        .first()
        .await?
    {
        Some(currency) => currency,
        None => {
            create!(Currency {
                code: currency_code.to_owned(),
                name: format!("{currency_code} test currency"),
                symbol: Some(if currency_code == "INR" { "₹" } else { "¤" }.to_owned()),
                currency_position: None,
            })
            .await?
        }
    };

    let channel = Channel::query()
        .filter(Channel::code.eq("default"))
        .first()
        .await?
        .expect("the default channel");
    let channel_id = channel.id;
    let mut channel = channel;
    update!(channel {
        base_currency_id: currency.id
    })
    .await?;

    db::table("channel_currencies")
        .filter(col("channel_id").eq(channel_id))
        .delete()
        .await?;
    db::table("channel_currencies")
        .insert(
            db::Values::new()
                .set("channel_id", channel_id)
                .set("currency_id", currency.id),
        )
        .await?;

    core::refresh().await?;

    Ok(())
}

pub async fn sell_in_inr() -> laravel::Result<()> {
    sell_in("INR").await
}

/// Rows the admin panel saved for Razorpay (`sales.payment_methods.razorpay.*`, the built-in
/// method's codes) for the default channel.
pub async fn panel(settings: &[(&str, &str)]) -> laravel::Result<()> {
    for (field, value) in settings {
        let code = format!("sales.payment_methods.razorpay.{field}");
        CoreConfig::query()
            .filter(CoreConfig::code.eq(code.as_str()))
            .delete()
            .await?;
        create!(CoreConfig {
            code: code,
            value: (*value).to_owned(),
            channel_code: Some("default".to_owned()),
            locale_code: None,
        })
        .await?;
    }

    core::refresh().await?;

    Ok(())
}

/// A simple product, priced in the channel's currency, created and filled in by an admin through
/// the catalog's endpoints, with stock in the default inventory source.
pub async fn product(app: &Application, price: &str) -> laravel::Result<Product> {
    let admin = Admin::factory().create().await?;
    let session = json!({ auth::admin::SESSION_KEY: admin.id });
    let sku = format!("razorpay-test-{}", laravel::str::uuid().simple());

    app.post(routes::url("admin.catalog.products.store", vec![])?)
        .with_session(session.clone())
        .header("accept", "application/json")
        .json(json!({ "type": "simple", "attribute_family_id": 1, "sku": sku }))
        .await
        .assert_successful();

    let product = Product::query()
        .filter(Product::sku.eq(sku.as_str()))
        .first()
        .await?
        .expect("the product is created");

    app.put(routes::url("admin.catalog.products.update", vec![product.id.into()])?)
        .with_session(session)
        .json(json!({
            "sku": sku,
            "url_key": sku,
            "name": "Razorpay test product",
            "short_description": "A product for Razorpay tests.",
            "description": "A product for Razorpay tests.",
            "price": price,
            "weight": 1,
            "channel": "default",
            "locale": "en",
            "status": 1,
            "visible_individually": 1,
            "new": 0,
            "featured": 0,
            "guest_checkout": 1,
            "inventories": { "1": 100 },
        }))
        .await
        .assert_redirect();

    Ok(product)
}

/// A guest shopping in one browser session.
pub struct Shopper<'a> {
    app: &'a Application,
    session: Mutex<Option<String>>,
    buy_now: Mutex<Option<String>>,
}

impl<'a> Shopper<'a> {
    pub fn new(app: &'a Application) -> Self {
        Self {
            app,
            session: Mutex::new(None),
            buy_now: Mutex::new(None),
        }
    }

    fn cookie_name(&self) -> String {
        self.app.config().session.cookie.clone()
    }

    fn keep(&self, response: TestResponse) -> TestResponse {
        if let Some(session) = response.cookie(&self.cookie_name()) {
            *self.session.lock().unwrap() = Some(session);
        }
        response
    }

    fn with_session(&self, request: laravel::testing::TestRequest) -> laravel::testing::TestRequest {
        match self.session.lock().unwrap().clone() {
            Some(session) => request.cookie(&self.cookie_name(), session),
            None => request,
        }
    }

    pub async fn get(&self, url: &str) -> TestResponse {
        let request = self.with_session(self.app.get(url));
        self.keep(request.await)
    }

    pub async fn post_json(&self, url: &str, mut body: Value) -> TestResponse {
        if let Some(token) = self.buy_now.lock().unwrap().clone() {
            body["buy_now"] = json!(token);
        }
        let request = self.with_session(self.app.post(url).header("accept", "application/json").json(body));
        self.keep(request.await)
    }

    pub async fn post_form(&self, url: &str, body: Value) -> TestResponse {
        let request = self.with_session(self.app.post(url).form(body));
        self.keep(request.await)
    }

    /// The product in the cart (or bought now), the address and free shipping. Returns the codes
    /// checkout lists.
    pub async fn prepare(&self, product: &Product, buy_now: bool) -> laravel::Result<Vec<String>> {
        let added = self
            .post_json(
                &routes::url("shop.api.checkout.cart.store", vec![])?,
                json!({ "product_id": product.id, "quantity": 1, "is_buy_now": i32::from(buy_now) }),
            )
            .await;
        added.assert_ok();

        if buy_now {
            let cart_id = added.json()["data"]["id"].as_u64().expect("the buy now cart has an id") as u32;
            *self.buy_now.lock().unwrap() = Some(rusty_register::checkout::cart::buy_now_token(cart_id)?);
        }

        let address = json!({
            "first_name": "Asha",
            "last_name": "Tester",
            "email": "shopper@example.test",
            "address": ["1 Test Road"],
            "city": "Bengaluru",
            "postcode": "560001",
            "phone": "9000000000",
            "country": "IN",
            "state": "KA",
        });
        let mut billing = address.clone();
        billing["use_for_shipping"] = json!(true);

        self.post_json(
            &routes::url("shop.checkout.onepage.addresses.store", vec![])?,
            json!({ "billing": billing, "shipping": address }),
        )
        .await
        .assert_ok();

        let methods = self
            .post_json(
                &routes::url("shop.checkout.onepage.shipping_methods.store", vec![])?,
                json!({ "shipping_method": "free_free" }),
            )
            .await;
        methods.assert_ok();

        Ok(methods.json()["payment_methods"]
            .as_array()
            .map(|methods| {
                methods
                    .iter()
                    .filter_map(|method| method["method"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default())
    }

    pub async fn choose(&self, method: &str) -> TestResponse {
        let url = routes::url("shop.checkout.onepage.payment_methods.store", vec![]).unwrap();
        self.post_json(&url, json!({ "payment": { "method": method } })).await
    }

    /// The product in the cart, and the method chosen; the methods checkout listed.
    pub async fn checkout_with(&self, product: &Product, method: &str) -> laravel::Result<Vec<String>> {
        let listed = self.prepare(product, false).await?;
        self.choose(method).await.assert_ok();

        Ok(listed)
    }

    /// Places the order; the response checkout answered with.
    pub async fn submit_order(&self) -> laravel::Result<TestResponse> {
        Ok(self
            .post_json(&routes::url("shop.checkout.onepage.orders.store", vec![])?, json!({}))
            .await)
    }

    /// Tries to place the order of a cart without an accepted method: checkout refuses, places
    /// nothing, and opens no Razorpay payment.
    pub async fn assert_no_order_is_placed(&self) -> laravel::Result<()> {
        let before = Order::query().count().await?;

        self.submit_order().await?.assert_status(500).assert_json_path(
            "message",
            rusty_register::support::translator::trans("shop::app.checkout.cart.specify-payment-method", &[]),
        );

        assert_eq!(Order::query().count().await?, before, "no order is placed");
        assert_eq!(
            RazorpayPayment::query().count().await?,
            0,
            "no Razorpay payment is opened"
        );

        Ok(())
    }

    /// Places the order; where checkout sends the shopper.
    pub async fn place_order(&self) -> laravel::Result<String> {
        let response = self.submit_order().await?;
        response.assert_ok();

        Ok(response.json()["data"]["redirect_url"]
            .as_str()
            .unwrap_or_default()
            .to_owned())
    }

    /// Razorpay's checkout window hands the payment back to the page's return form.
    pub async fn return_from_razorpay(&self, payment: &RazorpayPayment, fields: Value) -> TestResponse {
        self.post_form(&format!("/razorpay/return/{}", payment.reference), fields)
            .await
    }

    /// Returns with the payment, signed as Razorpay signs it.
    pub async fn return_signed(&self, payment: &RazorpayPayment, payment_id: &str) -> TestResponse {
        let order_id = payment
            .razorpay_order_id
            .clone()
            .expect("the payment has a Razorpay order");

        self.return_from_razorpay(
            payment,
            json!({
                "razorpay_payment_id": payment_id,
                "razorpay_order_id": order_id,
                "razorpay_signature": Razorpay::signature(&order_id, payment_id),
            }),
        )
        .await
    }
}

/// The page checkout sent the shopper to, the order it placed, and its Razorpay payment as stored.
pub async fn order_of(page_url: &str) -> laravel::Result<(Order, RazorpayPayment)> {
    let path = page_url.split('?').next().unwrap_or_default();
    let reference = path.rsplit('/').next().unwrap_or_default();
    let payment = RazorpayPayment::query()
        .filter(RazorpayPayment::reference.eq(reference))
        .first()
        .await?
        .expect("checkout opened a Razorpay payment");
    let order = Order::find_or_fail(payment.order_key()?).await?;

    Ok((order, payment))
}

/// The payment as stored now.
pub async fn reload(payment: &RazorpayPayment) -> laravel::Result<RazorpayPayment> {
    RazorpayPayment::find_or_fail(payment.id).await
}

/// A guest's order placed with Razorpay, and the payment page opened once, which creates its
/// Razorpay order.
pub async fn order_with<'a>(
    app: &'a Application,
    product: &Product,
) -> laravel::Result<(Shopper<'a>, String, Order, RazorpayPayment)> {
    let shopper = Shopper::new(app);
    shopper.checkout_with(product, "razorpay").await?;
    let page = shopper.place_order().await?;
    shopper
        .get(&page)
        .await
        .assert_ok()
        .assert_see("data-razorpay-state=\"pay\"");
    let (order, payment) = order_of(&page).await?;

    Ok((shopper, page, order, payment))
}

pub async fn transactions_of(order: &Order) -> laravel::Result<Vec<OrderTransaction>> {
    OrderTransaction::query()
        .filter(OrderTransaction::order_id.eq(order.id))
        .get()
        .await
}

pub async fn invoices_of(order: &Order) -> laravel::Result<Vec<Invoice>> {
    Invoice::query().filter(Invoice::order_id.eq(order.id)).get().await
}

pub async fn events_of(payment: &RazorpayPayment) -> laravel::Result<Vec<RazorpayEvent>> {
    RazorpayEvent::query()
        .filter(RazorpayEvent::payment_id.eq(payment.id))
        .order_by(RazorpayEvent::id)
        .get()
        .await
}

/// The order is paid once, by the Razorpay payment: an invoice, one captured transaction of the
/// order's amount, `processing`.
pub async fn assert_settled(
    order: &Order,
    payment: &RazorpayPayment,
    razorpay_payment_id: &str,
) -> laravel::Result<()> {
    let order = Order::find_or_fail(order.id).await?;
    let payment = reload(payment).await?;
    let transactions = transactions_of(&order).await?;
    let invoices = invoices_of(&order).await?;

    assert!(payment.is_paid(), "the payment is paid");
    assert_eq!(payment.paid_payment_id.as_deref(), Some(razorpay_payment_id));
    assert_eq!(order.status.as_deref(), Some(Order::STATUS_PROCESSING));
    assert_eq!(transactions.len(), 1, "one transaction");
    assert_eq!(transactions[0].transaction_id, razorpay_payment_id);
    assert_eq!(transactions[0].status.as_deref(), Some("captured"));
    assert_eq!(transactions[0].payment_method.as_deref(), Some("razorpay"));
    assert_eq!(transactions[0].amount, order.base_grand_total);
    assert_eq!(invoices.len(), 1, "one invoice");
    assert_eq!(transactions[0].invoice_id, invoices[0].id);
    assert_eq!(invoices[0].state.as_deref(), Some(Invoice::STATUS_PAID));
    assert_eq!(invoices[0].grand_total, order.grand_total);

    let additional = order
        .payment()
        .first()
        .await?
        .and_then(|payment| payment.additional)
        .unwrap_or_default();
    assert_eq!(additional["razorpay_payment_id"], razorpay_payment_id);
    assert_eq!(additional["razorpay_order_id"], json!(payment.razorpay_order_id));

    Ok(())
}

/// Nothing is paid: the order waits, with no transaction and no invoice.
pub async fn assert_unpaid(order: &Order, payment: &RazorpayPayment) -> laravel::Result<()> {
    let order = Order::find_or_fail(order.id).await?;

    assert!(!reload(payment).await?.is_paid(), "the payment is not paid");
    assert_eq!(order.status.as_deref(), Some(Order::STATUS_PENDING_PAYMENT));
    assert!(transactions_of(&order).await?.is_empty(), "no transaction");
    assert!(invoices_of(&order).await?.is_empty(), "no invoice");

    Ok(())
}

/// The money evidence of an order, printed for the report.
pub async fn evidence(scenario: &str, order: &Order, payment: &RazorpayPayment) -> laravel::Result<()> {
    let order = Order::find_or_fail(order.id).await?;
    let payment = reload(payment).await?;
    let transactions = transactions_of(&order).await?;
    let invoices = invoices_of(&order).await?;

    println!(
        "EVIDENCE scenario={scenario} order=#{} order_id={} amount={} paise ({} {}) payment_state={} razorpay_order_id={} razorpay_payment_id={} transactions={:?} invoices={:?} order_status={}",
        order.increment_id,
        order.id,
        payment.amount,
        order.grand_total.map(|total| total.to_string()).unwrap_or_default(),
        payment.currency,
        payment.state,
        payment.razorpay_order_id.unwrap_or_default(),
        payment.paid_payment_id.unwrap_or_default(),
        transactions
            .iter()
            .map(|transaction| (transaction.transaction_id.clone(), transaction.status.clone()))
            .collect::<Vec<_>>(),
        invoices
            .iter()
            .map(|invoice| (invoice.id, invoice.state.clone()))
            .collect::<Vec<_>>(),
        order.status.unwrap_or_default(),
    );

    Ok(())
}

/// A webhook delivery to the storefront.
pub async fn deliver_webhook(app: &Application, body: String, signature: &str, event_id: &str) -> TestResponse {
    app.post("/razorpay/webhook")
        .header("content-type", "application/json")
        .header("x-razorpay-signature", signature)
        .header("x-razorpay-event-id", event_id)
        .body(body)
        .await
}
