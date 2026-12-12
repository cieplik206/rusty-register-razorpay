//! Razorpay Standard Checkout for Rusty Register storefronts, in Indian rupees. Off until
//! `RAZORPAY_ENABLED` is set and a key pair of the active mode is configured; its settings are
//! edited in the admin panel (`Sales › Payment Methods › Razorpay`) or set in the environment.
//!
//! ```no_run
//! # use laravel::Application;
//! Application::configure().with_providers(|providers| {
//!     providers.add(rusty_register::RustyRegisterServiceProvider);
//!     providers.add(rusty_register_razorpay::RazorpayServiceProvider);
//! });
//! ```
//!
//! The core places the order once, in a transaction, and asks the plugin for the page the shopper
//! pays on ([`gateway::RazorpayGateway`]). The plugin creates the order's one Razorpay order
//! outside any transaction, opens Razorpay's checkout window, and settles the order once Razorpay's
//! API reports a payment captured for exactly that order, amount and currency.

pub mod admin;
pub mod client;
pub mod config;
pub mod gateway;
pub mod http;
pub mod lang;
pub mod models;
pub mod money;
pub mod payments;
mod sales;

use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;
use rusty_register::support::core::config as core_config;

pub use config::RazorpayConfig;
pub use gateway::RazorpayGateway;

laravel::db::migrations!(pub fn migrations = "database/migrations");

/// Registers the `razorpay` method with checkout, and the plugin's tables, pages, webhook, views,
/// assets and admin settings.
pub struct RazorpayServiceProvider;

impl ServiceProvider for RazorpayServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));
        app.migrations().add(migrations());
        app.views().namespace("razorpay", laravel::embed!("resources/views"));
        app.routing()
            .web(http::routes)
            .assets("razorpay", laravel::embed!("public"));

        gateway::register(app);
    }

    /// Adds the plugin's settings to the admin panel's configuration (`config('core')`), once the
    /// core registered it.
    async fn boot(&self, _app: &Container) -> laravel::Result<()> {
        admin::register();

        let key = "payment_methods.razorpay.title";
        if core_config::get(key).is_none() {
            let config = RazorpayConfig::current();
            let title = config
                .title
                .as_deref()
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .unwrap_or("Razorpay");
            core_config::set(key, title.into());
        }

        Ok(())
    }
}
