# Changelog

## 0.1.0 (2026-12-24)

First beta.

- `Courier` trait: book, bulk book, track, labels, cities, rates, COD reports, cancel.
- TCS (official ECOM API guide v1.0), plus Leopards, PostEx and Trax (beta, from open-source integrations).
- One `ShipmentStatus` model, integer `Paisa`, typed `Error`, `RetryPolicy` for reads (bookings are never retried), `AnyCourier`, `fake::FakeCourier`.
- `laravel` feature: `PkCourierServiceProvider`, `Couriers`, `ShipmentStatusChanged`, `poll`, a scheduled poller over a `TrackingSource`.
