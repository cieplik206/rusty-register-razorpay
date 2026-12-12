//! Another payment method, for the scenarios that need the storefront to take one besides
//! Razorpay: a stand-in a small test-only provider registers through the core's public payment
//! registry, as any payment package does. It is paid outside the store, takes every cart and sends
//! the shopper straight to the confirmation. No other plugin is involved.

use std::sync::Arc;

use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;
use rusty_register::checkout::cart::Cart;
use rusty_register::models::sales::Order;
use rusty_register::payment::gateways::{self, Gateway, GatewayFuture, Listing};
use rusty_register::support::routes;

/// The method's code, which no real package uses.
pub const CODE: &str = "plugin_suite_other";

/// Registers [`OtherMethod`].
pub struct OtherMethodProvider;

impl ServiceProvider for OtherMethodProvider {
    fn register(&self, app: &mut Registrar) {
        gateways::register(app, Arc::new(OtherMethod));
    }
}

/// A method paid outside the store, available for every cart.
pub struct OtherMethod;

impl Gateway for OtherMethod {
    fn code(&self) -> &str {
        CODE
    }

    fn is_available<'a>(&'a self, _cart: &'a Cart) -> GatewayFuture<'a, bool> {
        Box::pin(async { Ok(true) })
    }

    fn listing(&self) -> GatewayFuture<'_, Listing> {
        Box::pin(async {
            Ok(Listing {
                title: "Another method (test)".to_owned(),
                description: "Paid outside the store.".to_owned(),
                image: String::new(),
                sort: 1,
            })
        })
    }

    fn checkout_redirect<'a>(&'a self, _order: &'a Order) -> GatewayFuture<'a, String> {
        Box::pin(async { routes::url("shop.checkout.onepage.success", vec![]) })
    }
}
