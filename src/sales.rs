//! The core's public sales operations the plugin settles an order with.

use laravel::model::create;
use rusty_register::models::sales::{Invoice, Order, OrderComment};
use rusty_register::sales::invoices::{self, NewInvoice, NewInvoiceItems};

/// An invoice of every item quantity the order still has to invoice.
pub async fn invoice(order: &Order) -> laravel::Result<Invoice> {
    let items: Vec<(u32, i32)> = order
        .items()
        .get()
        .await?
        .iter()
        .filter(|item| item.qty_to_invoice() > 0)
        .map(|item| (item.id, item.qty_to_invoice()))
        .collect();

    invoices::create(
        NewInvoice {
            order_id: order.id,
            invoice: NewInvoiceItems { items },
        },
        None,
        None,
    )
    .await
}

/// The comment on the order, once: false when the order has it already.
pub async fn add_comment(order: &Order, comment: &str) -> laravel::Result<bool> {
    let exists = OrderComment::query()
        .filter(OrderComment::order_id.eq(order.id))
        .filter(OrderComment::comment.eq(comment))
        .exists()
        .await?;

    if exists {
        return Ok(false);
    }

    create!(OrderComment {
        order_id: Some(order.id),
        comment: comment.to_owned(),
        customer_notified: false,
    })
    .await?;

    Ok(true)
}
