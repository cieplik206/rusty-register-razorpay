# Notices

`rusty-register-razorpay` is MIT licensed (`LICENSE`). It was split out of
[Rusty Register](https://github.com/cieplik206/rusty-register), an independent Rust port of
[Bagisto](https://github.com/bagisto/bagisto), and keeps material that Rusty Register ported from
Bagisto's `Webkul\Razorpay` package:

| Material | Origin | License |
|---|---|---|
| `resources/views/checkout.html` (layout, styles and checkout script of the payment page) | `packages/Webkul/Razorpay/src/Resources/views/drop-in-ui.blade.php` | MIT, Copyright 2010-2025 Webkul Software (`LICENSE-BAGISTO.md`) |
| The `app.drop-in-ui` and `app.response` strings of `resources/lang/*.json` | `packages/Webkul/Razorpay/src/Resources/lang/*/app.php` | MIT, Copyright 2010-2025 Webkul Software (`LICENSE-BAGISTO.md`) |
| The `app.admin` strings of `resources/lang/*.json` (labels of the admin panel's section), except `status-info` | `packages/Webkul/Admin/src/Resources/lang/*/app.php` (`configuration.index.sales.payment-methods`) | MIT, Copyright 2010-2025 Webkul Software (`LICENSE-BAGISTO.md`) |
| `public/images/razorpay.png` | Bagisto's shop theme (`src/Resources/assets/images/razorpay.png`) | Shipped by Bagisto under MIT (`LICENSE-BAGISTO.md`) |

"Razorpay" and the Razorpay logo are trademarks of Razorpay Software Private Limited. The logo is
shown only to identify the payment method; this project is not affiliated with or endorsed by
Razorpay.
