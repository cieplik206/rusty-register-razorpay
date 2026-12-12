//! `GET /razorpay/fail/{reference}`: the shopper closed Razorpay's window without paying. The order
//! keeps waiting for its payment; the page offers to pay again.

use laravel::prelude::*;

use super::{payment_of, to_payment_page, to_success};
use crate::payments::record_event;

pub async fn show(Params(reference): Params<String>, session: Session) -> laravel::Result<Response> {
    let payment = payment_of(&reference).await?;

    if payment.is_paid() {
        return to_success(&session, &payment);
    }

    record_event(&payment, "cancel", None, None, "cancelled").await?;

    to_payment_page(&session, &payment, "app.response.payment.cancelled")
}
