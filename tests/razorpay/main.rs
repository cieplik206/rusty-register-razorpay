//! The plugin installed in a storefront of the pinned core, on PostgreSQL, paying through a fake
//! Razorpay API (`mock`). Every scenario goes through the storefront's own checkout.

mod mock;
mod other_method;
mod support;

mod availability;
mod checkout;
mod idempotency;
mod panel;
mod refusals;
mod webhooks;
