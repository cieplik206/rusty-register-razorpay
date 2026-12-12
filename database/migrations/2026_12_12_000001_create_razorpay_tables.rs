use laravel::db::{Transaction, col};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("razorpay_payments", |table| {
            table.id();
            table.integer("order_id").unique();
            table.foreign(["order_id"]).references("orders", ["id"]).cascade_on_delete();
            table.string("reference").length(80).unique();
            table.string("receipt").length(40).unique();
            table.big_integer("amount");
            table.string("currency").length(3);
            table.string("state").length(16).default("awaiting");
            table.string("key_id").length(64).nullable();
            table.string("razorpay_order_id").length(40).nullable().unique();
            table.string("order_claim").length(36).nullable();
            table.timestamp("order_claimed_at").nullable();
            table.integer("order_requests").default(0);
            table.string("paid_payment_id").length(40).nullable().unique();
            table.timestamp("paid_at").nullable();
            table.timestamps();
            table.check("razorpay_payments_state_check", col("state").is_in(["awaiting", "paid"]));
            table.check("razorpay_payments_currency_check", col("currency").eq("INR"));
            table.check("razorpay_payments_amount_check", col("amount").ge(100));
        })
        .await?;

    tx.schema()
        .create("razorpay_events", |table| {
            table.id();
            table.foreign_id("payment_id").nullable().references("razorpay_payments").cascade_on_delete();
            table.integer("order_id").nullable().index();
            table.string("source").length(16);
            table.string("event_id").length(64).nullable().unique();
            table.string("razorpay_order_id").length(40).nullable().index();
            table.string("razorpay_payment_id").length(40).nullable().index();
            table.string("status").length(16).nullable();
            table.string("outcome").length(32);
            table.timestamps();
        })
        .await
}
