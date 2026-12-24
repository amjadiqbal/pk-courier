//! # pk-courier
//!
//! **Unofficial** Rust client for Pakistani couriers: book shipments, track
//! them, fetch airway-bill labels, list cities, get rates, read cash-on-delivery
//! (COD) reports and cancel, through one [`Courier`] trait.
//!
//! | Courier | Feature | Evidence the client is built from |
//! |---|---|---|
//! | TCS | `tcs` | TCS's official ECOM API user guide v1.0 |
//! | Leopards | `leopards` | open-source integrations (beta) |
//! | PostEx | `postex` | open-source integrations (beta) |
//! | Trax / Sonic | `trax` | open-source integrations (beta) |
//!
//! Every courier maps its own status text into one [`ShipmentStatus`] and
//! keeps the raw text. Money is integer [`Paisa`]. Bookings are never retried
//! automatically (a retry could book twice); reads retry with backoff.
//! [`fake::FakeCourier`] lets you test without a network.
//!
//! ```
//! use pk_courier::{BookingRequest, Contact, Courier, Paisa, Parcel, ShipmentStatus, fake::FakeCourier};
//!
//! # tokio_test();
//! # fn tokio_test() { tokio::runtime::Runtime::new().unwrap().block_on(async {
//! let courier = FakeCourier::new();
//! let req = BookingRequest::new(
//!     "ORD-1001",
//!     Contact::new("Ayesha Khan", "03001234567", "House 12, Street 4, DHA Phase 5", "Lahore"),
//!     Parcel::new(500, "T-shirt"),
//!     Paisa::from_rupees(2_499),
//! );
//! let booking = courier.book(&req).await?;
//! courier.set_status(&booking.tracking_number, ShipmentStatus::Delivered);
//! assert!(courier.track(&booking.tracking_number).await?.status.is_delivered());
//! # Ok::<(), pk_courier::Error>(()) }).unwrap(); }
//! ```
//!
//! *Not affiliated with TCS, Leopards Courier, PostEx or Trax. Their names are
//! used only to say which services this crate talks to.*
#![cfg_attr(docsrs, feature(doc_auto_cfg))]

mod courier;
mod error;
mod model;
mod money;
mod status;

#[cfg(feature = "http")]
mod http;
#[cfg(feature = "http")]
mod json;

pub mod fake;

#[cfg(feature = "leopards")]
pub mod leopards;
#[cfg(feature = "postex")]
pub mod postex;
#[cfg(feature = "tcs")]
pub mod tcs;
#[cfg(feature = "trax")]
pub mod trax;

#[cfg(feature = "http")]
mod any;

#[cfg(feature = "laravel")]
pub mod laravel;

#[cfg(feature = "http")]
pub use any::AnyCourier;
pub use courier::{Capabilities, Courier};
pub use error::{Error, ErrorKind, Result};
#[cfg(feature = "http")]
pub use http::RetryPolicy;
pub use model::{
    Booking, BookingRequest, City, CodQuery, CodRecord, Contact, CourierKind, Environment, Label,
    Parcel, Rate, RateQuery, Tracking, TrackingEvent,
};
pub use money::Paisa;
pub use status::ShipmentStatus;
