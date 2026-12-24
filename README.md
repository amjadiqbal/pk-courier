# pk-courier

**Unofficial Pakistani courier client for Rust: TCS, Leopards, PostEx and Trax.** Book shipments, track them, fetch airway-bill labels, list cities, get rates, read cash-on-delivery (COD) reports and cancel, all through one `Courier` trait. It has one status model across couriers, typed errors, retries that can't double-book, a test fake and an optional Laravel Rust integration.

> **Beta (0.x).**
> - **TCS** is built from TCS's official *API User Guide v1.0*.
> - **Leopards, PostEx and Trax** have no public API documents. Their clients follow open-source integrations, so field names may differ on your account. Every request body can be overridden with `BookingRequest::extra`, and every host with `base_url`.
> - **Tested:** against mock servers built from the documented request and response examples.
> - **Not yet tested:** live bookings with any courier.
> - **Before you go live:** book one test shipment on each courier's sandbox, or one real shipment, with your own merchant account.
> - **Please report your results:** use the [courier test report](https://github.com/amjadiqbal/pk-courier/issues/new?template=courier-report.md) template.

```rust
let tcs = tcs::Client::new(tcs::Config::new(Environment::Sandbox, client_id, secret, user, pass, account, cost_center, shipper))?;
let order = BookingRequest::new("ORD-1001", Contact::new("Ayesha Khan", "03001234567", "House 12, DHA 5", "Karachi"), Parcel::new(500, "T-shirt"), Paisa::from_rupees(2_499));
let booking = tcs.book(&order).await?;                              // never retried: no double bookings
let label = tcs.label(&booking.tracking_number).await?;             // Label::Pdf(bytes)
if tcs.track(&booking.tracking_number).await?.status.is_delivered() { /* COD collected */ }
```

[![crates.io](https://img.shields.io/crates/v/pk-courier.svg)](https://crates.io/crates/pk-courier)
[![docs.rs](https://docs.rs/pk-courier/badge.svg)](https://docs.rs/pk-courier)
![MSRV 1.85](https://img.shields.io/badge/MSRV-1.85-informational)

> **Unofficial.** This crate is not affiliated with, endorsed by or supported by TCS, Leopards Courier, PostEx or Trax (Sonic). Those names belong to their owners and are used here only to say which services the crate talks to. You need your own merchant account with each courier.

## Install

```sh
cargo add pk-courier                                              # all four couriers
cargo add pk-courier --no-default-features --features tcs,postex  # only the ones you use
cargo add pk-courier --features laravel                           # Laravel Rust integration
```

## What it does

| | TCS (`tcs`) | Leopards (`leopards`, beta) | PostEx (`postex`, beta) | Trax (`trax`, beta) |
|---|---|---|---|---|
| Book | ✅ `booking/create` | ✅ `bookPacket` | ✅ `v3/create-order` | ✅ `shipment/book` |
| Bulk book | one by one | ✅ `batchBookPacket` | one by one | one by one |
| Track | ✅ | ✅ (many per call) | ✅ | ✅ |
| Label / airway bill | ✅ PDF | ✅ `slip_link` URL on the booking | ✅ invoice PDF | ✅ PDF |
| Cities | ✅ | ✅ (city ids) | ✅ | ✅ (city ids) |
| Rates | ❌ no API | ✅ tariff | ❌ no known API | ✅ `charges_calculate` |
| COD report | ✅ by date, CN or invoice | ✅ by CN | ✅ by CN | ✅ by CN |
| Cancel | ✅ | ✅ | ✅ | ✅ |
| Extra | reverse pickup, delivery-status list | | | |
| Sandbox host | `devconnect.tcscourier.com` | `merchantapistaging…` | none known | `app.sonic.pk` |
| API document | **public (official PDF)** | merchants only | not public | merchants only |

None of these couriers documents webhooks, so the Laravel integration polls.

**Across every courier:**

- **One status model.** `ShipmentStatus` has `Booked`, `PickedUp`, `InTransit`, `Delayed`, `OutForDelivery`, `AwaitingCollection`, `DeliveryFailed`, `Delivered`, `ReturnInProgress`, `Returned`, `Cancelled` and `Unknown`. It also has `is_final()`, `is_delivered()` and `is_return()`. The courier's own status text is always kept in `raw_status`, and text no rule recognises becomes `Unknown` rather than a guess.
- **Money is integer paisa** (`Paisa`), never `f64`. Amounts the courier returns as `"1,250.50"`, `"Rs. 99"` or `245.5` are parsed exactly.
- **Retries that can't double-book.** Reads (track, cities, rates, labels, COD reports) retry network errors, 429 and 5xx with backoff (`RetryPolicy`). Bookings and cancellations are never retried automatically. An expired TCS token is refreshed once, which is safe because a refused token means nothing was booked.
- **Typed errors.** `Error::Auth`, `Validation`, `NotFound`, `Unsupported`, `Rejected { code, message }`, `Status`, `Network` and `Decode` cover the failures, along with `kind()` and `is_retryable()`. Couriers that answer HTTP 200 with an error inside are still reported as errors.
- **Validated before sending.** Empty names or addresses, bad phone numbers, zero weight and TCS's Rs 250,000 COD limit are caught locally. Phone numbers like `+92 300 1234567` are normalised to `03001234567`.
- **`AnyCourier`** picks the courier at runtime, per order or per city.
- **Test fake.** `fake::FakeCourier` has scripted statuses (`set_status`), COD payouts (`set_paid`), injected failures (`fail_next`) and recorded bookings and cancellations. It refuses duplicate order references.

## Laravel Rust

With the `laravel` feature:

- `PkCourierServiceProvider` reads `.env` and registers `Couriers`, the configured clients. A courier with only part of its settings stops the boot, so a typo can't silently disable it.
- `poll(&couriers, &shipments)` tracks your open shipments, keeps each status in the cache and dispatches `ShipmentStatusChanged { courier, tracking_number, from, to, tracking }` for every change.
- `PkCourierServiceProvider::new().poll_with(source)` schedules that poll (`pk-courier:poll`, every `PK_COURIER_POLL_MINUTES`, without overlap) over your own `TrackingSource`.

The [module docs](https://docs.rs/pk-courier/latest/pk_courier/laravel/) list every variable. Laravel Rust 0.5 needs a recent Rust (1.99); the crate without `laravel` builds on 1.85.

## How it compares

No other Rust crate exists for Pakistani couriers. In other languages, open source covers only Leopards and PostEx, and those packages are small or abandoned. See [docs/COMPARISON.md](docs/COMPARISON.md).

| | pk-courier | softechies/pk-courier-sdk (TS) | ahid-technologies/leopards-courier (PHP) | developifynet/leopardscod-php |
|---|---|---|---|---|
| Couriers | TCS, Leopards, PostEx, Trax | Leopards, PostEx | Leopards | Leopards |
| Labels / airway bills | ✅ | ❌ | ❌ | ❌ |
| Rates | ✅ where the courier has an API | ❌ | ✅ | ❌ |
| COD reports | ✅ | partial | ❌ | ❌ |
| One status model | ✅ | ✅ | ❌ | ❌ |
| Status polling + events | ✅ (Laravel Rust) | partial | ❌ | ❌ |
| Never retries bookings | ✅ | ❌ | ❌ | ❌ |
| Test fake | ✅ | ✅ | ❌ | ❌ |
| Published, maintained | ✅ | not on npm | 12 downloads | abandoned 2023 |

## Known unknowns

These are honest gaps, because no live merchant account has been used yet.

- **TCS:** the booking reply's exact JSON keys aren't shown in the guide, so the consignment number is looked up under its known spellings (`consignmentNo`, `consignmentno`, `consignmentNumber`, `cn`). The items list key is assumed to be `items`. Several production links in the guide have typos, and two endpoints have their sandbox and production labels swapped, so `base_url` is configurable. Production access needs TCS's UAT sign-off.
- **Leopards:** field names come from open-source integrations. These are unverified: the `packets` key for bulk booking, `cn_numbers` for cancel, the tariff and payment-report field names, and the status list.
- **PostEx:** no sandbox host is known. These are unverified: `v1/cancel-order` (PUT), `v1/get-invoice` (label) and `v1/payment-status/{tn}`. So are the status list (`Unbooked`, `PostEx WareHouse`, `Out For Return`, …) and the settlement fields.
- **Trax:** success is assumed to be `status: 0`. The tracking-history keys and the status list come from integrations, not from Trax's v1.8 PDF. `charges_mode_id` defaults to `2`; check it against your account.
- **All:** tracking timestamps are kept as the courier wrote them (formats differ). Webhooks aren't documented by any of them.

A courier test report closes these one by one.

## Planned

- **0.2:** Call Courier, BlueEx and M&P (open-source integrations exist), and an optional `waba` feature to send WhatsApp order updates on `ShipmentStatusChanged`.
- **Later:** Rider, Swyft, Daewoo FastEx, Forrun, Tranzo and Pakistan Post, once their APIs are documented.

## Support

- **Bugs and questions:** [GitHub issues](https://github.com/amjadiqbal/pk-courier/issues).
- **Live test results:** the courier test report template.
- **Payments:** see [`pk-payments`](https://crates.io/crates/pk-payments) for JazzCash and Easypaisa.
- **WhatsApp:** see [`waba`](https://crates.io/crates/waba) for the WhatsApp Business Cloud API.

Made by [Amjad Iqbal](https://amjad.com.pk). Need a courier, payment or WhatsApp integration built for your shop? [Get in touch](https://amjad.com.pk).

## License

MIT or Apache-2.0, at your option.
