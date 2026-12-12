# rusty-register-razorpay

[Razorpay](https://razorpay.com/) Standard Checkout for [Rusty Register](https://github.com/cieplik206/rusty-register) shops on Laravel for Rust and PostgreSQL. Payments are taken in **Indian rupees (INR) only**.

The plugin has its own migrations, configuration, admin settings, payment page, translations (the 23 locales of the former built-in method), logo and tests. It is **off by default**.

It replaces the Razorpay method that used to be built into the core, under the same method code, `razorpay`, so carts and orders that name it keep working.

## How a payment works

1. Checkout lists `razorpay` only when all of these hold. Each is checked before the method is listed, again when the shopper chooses it, and again when the order is placed:
   - `RAZORPAY_ENABLED` is on;
   - the panel's status switch is not saved as off for the channel;
   - a key pair of the active mode is configured;
   - the cart is in INR and totals at least ₹1.00.
2. The core places the order **once**, in a database transaction. In that same transaction the plugin opens the order's payment (amount in paise, `razorpay_payments`), sets the order to `pending_payment`, and returns a stable local URL: `/razorpay/checkout/{reference}`. No request goes to Razorpay inside the transaction.
3. The payment page creates the order's **one** Razorpay order (`POST /v1/orders`) outside any transaction, then opens Razorpay's checkout window with the key id. The key secret never reaches the browser.
4. When the shopper pays, Razorpay's window hands back `razorpay_payment_id`, `razorpay_order_id` and `razorpay_signature`. The page posts them to `/razorpay/return/{reference}`. The order is settled only when all of these checks pass:
   - the returned `razorpay_order_id` is the order's own Razorpay order;
   - the signature is the HMAC-SHA256 of `order_id|payment_id` under the key secret;
   - the configured key belongs to the same Razorpay account the order was created under;
   - Razorpay's API (`GET /v1/payments/{id}`), asked with the plugin's key, reports the payment as **`captured`**, for **that Razorpay order**, for **exactly the order's amount in paise**, in **INR**;
   - the payment id has not paid any other order (including orders the built-in method paid).

   The browser's return proves nothing by itself.
5. Settling happens once, under row locks on the payment and the order:
   - an invoice for what is left to invoice;
   - one `order_transactions` row (`transaction_id` = Razorpay's `pay_…` id, `status` = `captured`, `type` and `payment_method` = `razorpay`);
   - the Razorpay ids on the order payment's `additional`, where the built-in method kept them;
   - the order moves to `processing`;
   - a comment is added.

### What else confirms a payment

- **A later visit to the payment page** asks Razorpay for the payments of the order's Razorpay order (`GET /v1/orders/{id}/payments`) and settles a captured one. This covers a shopper who paid and closed the window, and a return that was lost.
- **The optional webhook** (`POST /razorpay/webhook`) handles `payment.captured`, `payment.authorized`, `payment.failed` and `order.paid`:
  - its `X-Razorpay-Signature` is checked against `RAZORPAY_WEBHOOK_SECRET`;
  - the event only names the payment, which is read again from Razorpay's API before anything is settled;
  - a repeated delivery (same `X-Razorpay-Event-Id`) changes nothing;
  - when Razorpay's API can't be reached, the endpoint answers 503 so that Razorpay delivers the event again.

### Retries and concurrency

- **Order placement:** a repeated or concurrent order submission ends on the same order and the same payment page (the core locks the cart; the plugin keeps one payment per order, enforced by a unique `order_id`).
- **Creating the Razorpay order:** the right to create it is claimed under a row lock and released after the request. A concurrent page load waits on a short "preparing" page instead of creating a second order. A request that follows a lost answer first looks the order up by its unique receipt (`GET /v1/orders?receipt=…`), so Razorpay's order is never created twice for one order.
- **Returns:** concurrent or repeated returns, webhooks and page checks settle the order once.
- **A second captured payment** of a paid order, and a payment captured for a canceled order, are left untouched and commented on the order for a refund in the Razorpay Dashboard.
- **Payments waiting for capture:** an `authorized` payment shows a "confirming your payment" page that checks again every few seconds. A `failed` payment lets the shopper pay again.
- **Closing Razorpay's window** (`/razorpay/fail/{reference}`) keeps the order waiting and offers to pay again with the same Razorpay order.

## Installing

1. Add the crate next to the core:

   ```toml
   [dependencies]
   rusty-register = { git = "https://github.com/cieplik206/rusty-register.git", branch = "main" }
   rusty-register-razorpay = { git = "https://github.com/cieplik206/rusty-register-razorpay.git", branch = "main" }
   ```

   Then run `cargo generate-lockfile` for a new app, or `cargo check` to update an existing lockfile.

2. Register the provider after the core's:

   ```rust
   .with_providers(|providers| {
       providers.add(rusty_register::RustyRegisterServiceProvider);
       providers.add(rusty_register_razorpay::RazorpayServiceProvider);
   })
   ```

3. Migrate. This creates `razorpay_payments` and `razorpay_events`:

   ```bash
   cargo run --locked -- migrate
   ```

4. Configure the plugin from [`examples/razorpay.env.example`](examples/razorpay.env.example). Every value in that file is fictitious. Keep real keys in the shop's environment, never in Git.

5. Optionally, in the Razorpay Dashboard, add a webhook:
   - URL: `https://<shop>/razorpay/webhook`;
   - events: `payment.captured`, `payment.authorized`, `payment.failed` and `order.paid`;
   - secret: the value of `RAZORPAY_WEBHOOK_SECRET`.

`tools/install-check.sh` repeats this whole sequence in an empty directory, outside this repository. It uses a minimal host (`host/`: the core and this plugin only), publishes the core's views, migrates an empty database, and runs the host's tests:

```bash
DATABASE_URL=postgres://postgres:postgres@127.0.0.1:5432/razorpay_host \
TEST_DATABASE_URL=postgres://postgres:postgres@127.0.0.1:5432/razorpay_host_testing \
tools/install-check.sh
```

The host's tests check two things: that checkout leaves Razorpay out until it is enabled, and that a simple product can be bought through the storefront and a fake Razorpay API. Set `PLUGIN_GIT` and `PLUGIN_REV` to install the plugin from a Git revision instead of the checkout. Set `CORE_PATCH` to test against a local core checkout.

## Configuration

| Variable | Default | Meaning |
|---|---|---|
| `RAZORPAY_ENABLED` | `false` | Offer Razorpay at checkout at all. |
| `RAZORPAY_SANDBOX` | panel's value, else `true` | Test mode. A `rzp_live_` key is refused in test mode, a `rzp_test_` key in live mode. |
| `RAZORPAY_KEY_ID`, `RAZORPAY_KEY_SECRET` | panel's pair for the mode | The API key pair. Set both or neither. |
| `RAZORPAY_WEBHOOK_SECRET` | none | Turns the webhook on. Without it, `/razorpay/webhook` answers 404. |
| `RAZORPAY_TITLE`, `RAZORPAY_DESCRIPTION`, `RAZORPAY_SORT` | panel's values, else translations and `2` | How checkout lists the method. |
| `RAZORPAY_MERCHANT_NAME`, `RAZORPAY_MERCHANT_DESCRIPTION` | panel's values | What Razorpay's window shows. |
| `RAZORPAY_THEME_COLOR` | `#0041FF` | The accent colour of Razorpay's window. |
| `RAZORPAY_TIMEOUT` | `15` | Seconds a request to Razorpay may take. |
| `RAZORPAY_API_URL` | `https://api.razorpay.com/v1` | Only for a local test double. |
| `RAZORPAY_LEGACY_SETTINGS` | `true` | Read the panel's settings for what is unset, and its status switch. Off: the environment alone. |

Every value the environment leaves unset is read from the admin panel; see the next section.

### Settings in the admin panel

The plugin adds its own section to the panel's configuration: **Configure › Sales › Payment Methods › Razorpay**. The core no longer has to ship it.

**Fields.** The section has the built-in method's fields, under its codes:

| Field | Saved per |
|---|---|
| `active` | channel |
| `title`, `description` | channel and locale |
| `image` | channel |
| `merchant_name`, `merchant_desc` | channel |
| `client_id`, `client_secret` | channel |
| `sandbox` | channel |
| `test_client_id`, `test_client_secret` | channel |
| `sort` | channel |

The fields keep the built-in method's validation, for example `max:200`, the image types, and `integer|min:1` for `sort`.

**What the form shows.** The form shows what the panel saved. Where nothing is saved, it shows the plugin's own defaults: status on, test mode, title `Razorpay`, sort `2`. It never shows the `RAZORPAY_*` environment. The section declares no keys or secrets of its own. Secrets typed into the panel are stored in `core_config` like every other panel setting.

**How the section is registered.**
- At boot, the provider merges the section into the core's configuration tree (`config('core')`). The admin screens, their validation and their search all read that tree.
- Registering again changes nothing.
- A section the core still ships under the same key is merged with the plugin's, field by field, so the section is listed once.
- Fields another package added to the section are kept.

**Labels.**
- While the core still has a label's translation, the label uses the core's key, so the panel shows it in the admin's language.
- A label the core no longer has, such as the operator-specific ones, falls back to the plugin's own string in the application's locale (`APP_LOCALE`). The plugin carries those strings in all 23 locales.

**Status switch.**
- The panel's status switch can take Razorpay out of a channel's checkout.
- It never turns Razorpay on by itself: `RAZORPAY_ENABLED` must be on too.
- With nothing saved, the environment alone decides.
- As for every payment method, the panel refuses a save that would switch off the only method it names.

### Upgrading from the built-in method

A shop that configured Razorpay in the admin panel keeps its settings. The panel section keeps the built-in method's codes (`sales.payment_methods.razorpay.*` in `core_config`), so the saved rows load into the plugin's form and stay editable.

When a value is not set in the environment, the plugin uses the row saved for the current channel and locale:

- `active`;
- `sandbox`;
- `client_id`, `client_secret`, `test_client_id`, `test_client_secret`;
- `title`, `description`;
- `merchant_name`, `merchant_desc`;
- `image`;
- `sort`.

Only rows the shop actually saved are read. Defaults that the core ships in its configuration files, including its placeholder test keys, are never used.

**After deploying the plugin:**
- Set `RAZORPAY_ENABLED=true`.
- A shop that had switched the built-in method off in the panel also switches it back on there.

**Run the plugin on a core without the built-in method.** A core that still has the built-in method shares the code `razorpay` and the panel settings with the plugin. Switched on there, it would be listed next to the plugin.

**Old orders.** Orders the built-in method paid stay as they are, and their payment ids can't pay a second order.

## Routes

| Route | What it does |
|---|---|
| `GET /razorpay/checkout/{reference}` | The payment page. It checks for a captured payment, creates the Razorpay order once, and opens Razorpay's window. |
| `POST /razorpay/return/{reference}` | Razorpay's handoff after payment (CSRF-protected form of the page). Throttled to 30 a minute. |
| `GET /razorpay/fail/{reference}` | The shopper closed Razorpay's window. |
| `POST /razorpay/webhook` | Razorpay's signed webhook. No CSRF. Off without `RAZORPAY_WEBHOOK_SECRET`. |

The `reference` is `{order id}-{uuid}`, and the uuid makes it unguessable.

## What is stored and logged

- `razorpay_payments`: one row per order. It holds:
  - the amount in paise (`bigint`, at least 100), and the currency (`INR`);
  - the receipt;
  - the key id (never the secret) of the account that created the Razorpay order;
  - the Razorpay order id;
  - the creation claim and the number of creation requests;
  - the state (`awaiting` or `paid`), and the id of the payment that paid it.
- `razorpay_events`: every return, webhook, page check and cancellation, with Razorpay's ids, the payment's status and the plugin's outcome (for example `settled`, `bad_signature`, `ignored_mismatch`).
- **Logs** carry the order id, payment row id and Razorpay's ids and statuses. They never carry keys or secrets: `Debug` on the configuration redacts them.
- **Card and UPI data** never reach the shop.

## Tests

```bash
TEST_DATABASE_URL=postgres://postgres:postgres@127.0.0.1:5432/razorpay_testing cargo test --locked
```

Every scenario runs through the real provider and the storefront's own checkout on PostgreSQL. Razorpay's API is played by a stateful fake on the framework's HTTP client fake (`tests/razorpay/mock.rs`), which checks basic auth and refuses every other host, so no request leaves the machine. Its keys are fictitious.

The suite covers:

- installation, the switch, keys and mode, INR only;
- the panel section: listed once, read and saved with its codes, channels, locales and validation, never showing the environment, and its status switch;
- listing and choosing the method;
- a cart and buy now;
- exact paise for several amounts;
- the stable payment page;
- payments waiting for capture, and closing the window;
- bad, missing or foreign signatures;
- payments of another order, amount or currency;
- failed and refunded payments;
- payment ids that already paid an order;
- Razorpay out of reach;
- a second captured payment;
- lost answers, concurrent page loads, concurrent returns and repeated order submissions;
- the webhook;
- the panel settings of upgraded shops, and an account change;
- the state of the order, transaction and invoice in the database.

## License

MIT (`LICENSE`). The payment page, the inherited strings and the logo come from Bagisto's Razorpay package (MIT, `LICENSE-BAGISTO.md`); see `NOTICE.md`. "Razorpay" is a trademark of Razorpay Software Private Limited; this project is not affiliated with Razorpay.
