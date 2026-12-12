//! The `razorpay` method as the core's checkout sees it, registered with the core's payment
//! gateway registry under the code the built-in method used, so carts and orders that name it
//! keep working.

use std::sync::Arc;

use laravel::container::Registrar;
use rusty_register::checkout::cart::Cart;
use rusty_register::models::sales::Order;
use rusty_register::payment::gateways::{self, Gateway, GatewayFuture, Listing};

use crate::config::Settings;
use crate::money::{CURRENCY, MINIMUM_AMOUNT, minor_units};
use crate::payments;

/// The method's code in carts and orders.
pub const CODE: &str = "razorpay";

/// Registers the method with checkout.
pub fn register(app: &Registrar) {
    gateways::register(app, Arc::new(RazorpayGateway));
}

/// Razorpay Standard Checkout, paid in rupees.
pub struct RazorpayGateway;

impl Gateway for RazorpayGateway {
    fn code(&self) -> &str {
        CODE
    }

    fn is_available<'a>(&'a self, cart: &'a Cart) -> GatewayFuture<'a, bool> {
        Box::pin(async move { is_available(cart).await })
    }

    fn listing(&self) -> GatewayFuture<'_, Listing> {
        Box::pin(async move {
            let settings = Settings::load().await?;

            Ok(Listing {
                title: settings.title(),
                description: settings.description(),
                image: image(&settings).await?,
                sort: settings.sort,
            })
        })
    }

    fn checkout_redirect<'a>(&'a self, order: &'a Order) -> GatewayFuture<'a, String> {
        Box::pin(async move { payments::open(order).await })
    }
}

/// Switched on with a key pair of its mode, for a cart in rupees of at least ₹1.00. Checked before
/// checkout lists the method, and again when the shopper picks it and places the order.
pub async fn is_available(cart: &Cart) -> laravel::Result<bool> {
    if !Settings::load().await?.is_offered() {
        return Ok(false);
    }

    let Some(model) = cart.get_cart().await? else {
        return Ok(false);
    };

    let in_rupees = model
        .cart_currency_code
        .as_deref()
        .is_some_and(|currency| currency.eq_ignore_ascii_case(CURRENCY));
    let amount = model.grand_total.as_ref().and_then(minor_units).unwrap_or(0);

    Ok(in_rupees && amount >= MINIMUM_AMOUNT)
}

/// The logo the shop uploaded through the panel, else the plugin's own.
pub async fn image(settings: &Settings) -> laravel::Result<String> {
    match &settings.image_path {
        Some(path) => laravel::storage::url(path).await,
        None => Ok(laravel::url::vendor_asset("razorpay", "images/razorpay.png")),
    }
}
