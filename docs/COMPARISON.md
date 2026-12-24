# Existing Pakistani courier packages (checked 2026-12-24)

| Package | Language | Couriers | Users | Last release |
|---|---|---|---|---|
| softechies/pk-courier-sdk | TypeScript | Leopards, PostEx | 0 stars, not on npm | 2026-10-10 |
| ahid-technologies/leopards-courier | PHP / Laravel | Leopards | 12 downloads | 2025-05 |
| developifynet/leopardscod-php | PHP | Leopards | 365 downloads, 10 stars | 2023 (abandoned) |
| cw-alihyder/postex-laravel | PHP / Laravel | PostEx | 57 downloads, source gone | — |
| kpostex | npm | PostEx | — | 0.0.2 (2022) |
| Leopards MCP servers (3) | Python | Leopards | — | 2026-11 |

No open-source client was found for TCS, Trax, M&P, Call Courier, BlueEx, Rider, Swyft or Pakistan Post. The WooCommerce plugins found (TCS + Leopards; a ~10-courier tracker) work only through their makers' paid services. No crate exists on crates.io.

What none of them have together: labels, COD settlement reports across couriers, one status model, status polling with events, bookings that are never retried, typed errors and a test fake. pk-courier has all of them.
