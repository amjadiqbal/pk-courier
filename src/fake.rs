//! A courier for tests: no network, scripted statuses, recorded calls.
//!
//! ```
//! use pk_courier::fake::FakeCourier;
//! use pk_courier::{BookingRequest, Contact, Courier, ErrorKind, Paisa, Parcel, ShipmentStatus};
//! # tokio::runtime::Runtime::new().unwrap().block_on(async {
//! let fake = FakeCourier::new();
//! let req = BookingRequest::new("ORD-1", Contact::new("Ali", "03001234567", "Street 1", "Karachi"),
//!     Parcel::new(800, "Shoes"), Paisa::from_rupees(3_200));
//! let b = fake.book(&req).await.unwrap();
//! assert_eq!(fake.bookings().len(), 1);
//! // The same order reference is refused, like a careful real integration should.
//! assert_eq!(fake.book(&req).await.unwrap_err().kind(), ErrorKind::Rejected);
//! fake.set_status(&b.tracking_number, ShipmentStatus::OutForDelivery);
//! assert_eq!(fake.track(&b.tracking_number).await.unwrap().status, ShipmentStatus::OutForDelivery);
//! # });
//! ```

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{Value, json};

use crate::courier::{Capabilities, Courier};
use crate::error::{Error, Result};
use crate::model::{
    Booking, BookingRequest, City, CodQuery, CodRecord, CourierKind, Label, Rate, RateQuery,
    Tracking, TrackingEvent,
};
use crate::money::Paisa;
use crate::status::ShipmentStatus;

const KIND: CourierKind = CourierKind::Fake;

#[derive(Debug, Default)]
struct State {
    next: u64,
    bookings: Vec<Booking>,
    requests: BTreeMap<String, BookingRequest>,
    history: BTreeMap<String, Vec<ShipmentStatus>>,
    paid: BTreeMap<String, bool>,
    failures: VecDeque<Error>,
    cancelled: Vec<String>,
}

/// An in-memory courier. Clones share state.
#[derive(Debug, Clone, Default)]
pub struct FakeCourier {
    state: Arc<Mutex<State>>,
}

/// The minimal PDF the fake returns as a label.
pub const FAKE_PDF: &[u8] = b"%PDF-1.4\n% pk-courier fake label\n%%EOF\n";

impl FakeCourier {
    /// Empty.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Move a shipment to `status` (appends to its history).
    pub fn set_status(&self, tracking_number: &str, status: ShipmentStatus) {
        self.lock()
            .history
            .entry(tracking_number.to_owned())
            .or_default()
            .push(status);
    }

    /// Mark a shipment's COD as paid out.
    pub fn set_paid(&self, tracking_number: &str) {
        self.lock().paid.insert(tracking_number.to_owned(), true);
    }

    /// The next call (any operation) fails with `error`.
    pub fn fail_next(&self, error: Error) {
        self.lock().failures.push_back(error);
    }

    /// Every booking made, in order.
    #[must_use]
    pub fn bookings(&self) -> Vec<Booking> {
        self.lock().bookings.clone()
    }

    /// Tracking numbers cancelled, in order.
    #[must_use]
    pub fn cancelled(&self) -> Vec<String> {
        self.lock().cancelled.clone()
    }

    fn take_failure(&self) -> Result<()> {
        match self.lock().failures.pop_front() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn known(&self, tn: &str) -> Result<()> {
        if self.lock().history.contains_key(tn) {
            Ok(())
        } else {
            Err(Error::NotFound {
                courier: KIND,
                message: tn.to_owned(),
            })
        }
    }
}

impl Courier for FakeCourier {
    fn kind(&self) -> CourierKind {
        KIND
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            bulk_booking: true,
            label: true,
            rates: true,
            cancel: true,
            cod_report: true,
            batch_tracking: true,
        }
    }

    async fn book(&self, req: &BookingRequest) -> Result<Booking> {
        self.take_failure()?;
        req.validate()?;
        let mut s = self.lock();
        if s.bookings.iter().any(|b| b.order_ref == req.order_ref) {
            return Err(Error::Rejected {
                courier: KIND,
                code: Some("duplicate".into()),
                message: format!("order {} is already booked", req.order_ref),
            });
        }
        s.next += 1;
        let tn = format!("FAKE{:08}", s.next);
        let b = Booking {
            courier: KIND,
            tracking_number: tn.clone(),
            order_ref: req.order_ref.clone(),
            label_url: None,
            raw: json!({ "tracking_number": tn }),
        };
        s.bookings.push(b.clone());
        s.requests.insert(tn.clone(), req.clone());
        s.history.insert(tn, vec![ShipmentStatus::Booked]);
        Ok(b)
    }

    async fn track(&self, tracking_number: &str) -> Result<Tracking> {
        self.take_failure()?;
        self.known(tracking_number)?;
        let s = self.lock();
        let h = &s.history[tracking_number];
        let events: Vec<TrackingEvent> = h
            .iter()
            .map(|st| TrackingEvent {
                at: None,
                status: *st,
                raw_status: st.as_str().to_owned(),
                location: None,
            })
            .collect();
        let status = *h.last().unwrap_or(&ShipmentStatus::Booked);
        Ok(Tracking {
            courier: KIND,
            tracking_number: tracking_number.to_owned(),
            status,
            raw_status: status.as_str().to_owned(),
            events,
            raw: Value::Null,
        })
    }

    async fn label(&self, tracking_number: &str) -> Result<Label> {
        self.take_failure()?;
        self.known(tracking_number)?;
        Ok(Label::Pdf(FAKE_PDF.to_vec()))
    }

    async fn cancel(&self, tracking_number: &str) -> Result<()> {
        self.take_failure()?;
        self.known(tracking_number)?;
        let mut s = self.lock();
        let current = s.history[tracking_number].last().copied();
        if current != Some(ShipmentStatus::Booked) {
            return Err(Error::Rejected {
                courier: KIND,
                code: None,
                message: "only booked shipments can be cancelled".into(),
            });
        }
        if let Some(h) = s.history.get_mut(tracking_number) {
            h.push(ShipmentStatus::Cancelled);
        }
        s.cancelled.push(tracking_number.to_owned());
        Ok(())
    }

    async fn cities(&self) -> Result<Vec<City>> {
        self.take_failure()?;
        Ok([
            "Karachi",
            "Lahore",
            "Islamabad",
            "Rawalpindi",
            "Faisalabad",
            "Multan",
            "Peshawar",
            "Quetta",
        ]
        .iter()
        .map(|n| City {
            id: n.to_ascii_uppercase(),
            name: (*n).to_owned(),
        })
        .collect())
    }

    /// Rs 200 for the first kg, Rs 100 per extra kg (or part), plus 1% of COD.
    async fn rate(&self, q: &RateQuery) -> Result<Rate> {
        self.take_failure()?;
        let kg = u64::from(q.weight_grams.max(1)).div_ceil(1000);
        let charge =
            Paisa::from_rupees(200 + (kg - 1) * 100).as_paisa() + q.cod_amount.as_paisa() / 100;
        Ok(Rate {
            courier: KIND,
            charge: Paisa::new(charge),
            raw: Value::Null,
        })
    }

    async fn cod_report(&self, q: &CodQuery) -> Result<Vec<CodRecord>> {
        self.take_failure()?;
        let s = self.lock();
        let tns: Vec<String> = match q {
            CodQuery::TrackingNumbers(t) => t.clone(),
            _ => s
                .bookings
                .iter()
                .map(|b| b.tracking_number.clone())
                .collect(),
        };
        Ok(tns
            .iter()
            .filter_map(|tn| {
                let req = s.requests.get(tn)?;
                Some(CodRecord {
                    courier: KIND,
                    tracking_number: tn.clone(),
                    order_ref: Some(req.order_ref.clone()),
                    cod_amount: Some(req.cod_amount),
                    charges: Some(Paisa::from_rupees(200)),
                    paid: Some(s.paid.get(tn).copied().unwrap_or(false)),
                    paid_on: None,
                    status: s.history.get(tn).and_then(|h| h.last().copied()),
                    raw: Value::Null,
                })
            })
            .collect())
    }
}
