//! The trait every courier implements.

use std::future::Future;

use crate::error::{Error, Result};
use crate::model::{
    Booking, BookingRequest, City, CodQuery, CodRecord, CourierKind, Label, Rate, RateQuery,
    Tracking,
};

/// What a courier's API offers. Calls outside it return [`Error::Unsupported`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
#[allow(clippy::struct_excessive_bools)]
pub struct Capabilities {
    /// A native bulk-booking call (otherwise [`Courier::book_bulk`] books one by one).
    pub bulk_booking: bool,
    /// Label / airway bill.
    pub label: bool,
    /// Rate quotes.
    pub rates: bool,
    /// Cancellation.
    pub cancel: bool,
    /// COD reports.
    pub cod_report: bool,
    /// Several tracking numbers in one call.
    pub batch_tracking: bool,
}

/// A courier: book, track, label, cities, rates, COD reports, cancel.
///
/// Implemented by [`crate::tcs::Client`], [`crate::leopards::Client`],
/// [`crate::postex::Client`], [`crate::trax::Client`], [`crate::AnyCourier`]
/// and [`crate::fake::FakeCourier`].
pub trait Courier: Send + Sync {
    /// Which courier.
    fn kind(&self) -> CourierKind;

    /// What its API offers.
    fn capabilities(&self) -> Capabilities;

    /// Book one shipment. **Never retried automatically**: on a network error
    /// the booking may or may not exist, so look it up before booking again.
    fn book(&self, req: &BookingRequest) -> impl Future<Output = Result<Booking>> + Send;

    /// Book several. Returns one result per request, in order. Couriers with a
    /// native bulk call use it; others book one at a time.
    fn book_bulk(
        &self,
        reqs: &[BookingRequest],
    ) -> impl Future<Output = Result<Vec<Result<Booking>>>> + Send {
        async move {
            let mut out = Vec::with_capacity(reqs.len());
            for r in reqs {
                out.push(self.book(r).await);
            }
            Ok(out)
        }
    }

    /// Current status and history.
    fn track(&self, tracking_number: &str) -> impl Future<Output = Result<Tracking>> + Send;

    /// Track several. Errors for single numbers are returned in place.
    fn track_many(
        &self,
        tracking_numbers: &[String],
    ) -> impl Future<Output = Vec<Result<Tracking>>> + Send {
        async move {
            let mut out = Vec::with_capacity(tracking_numbers.len());
            for t in tracking_numbers {
                out.push(self.track(t).await);
            }
            out
        }
    }

    /// The airway bill / label.
    fn label(&self, tracking_number: &str) -> impl Future<Output = Result<Label>> + Send {
        let _ = tracking_number;
        let kind = self.kind();
        async move {
            Err(Error::Unsupported {
                courier: kind,
                operation: "labels",
            })
        }
    }

    /// Cancel before pickup.
    fn cancel(&self, tracking_number: &str) -> impl Future<Output = Result<()>> + Send {
        let _ = tracking_number;
        let kind = self.kind();
        async move {
            Err(Error::Unsupported {
                courier: kind,
                operation: "cancellation",
            })
        }
    }

    /// Cities it serves.
    fn cities(&self) -> impl Future<Output = Result<Vec<City>>> + Send;

    /// A delivery charge quote.
    fn rate(&self, query: &RateQuery) -> impl Future<Output = Result<Rate>> + Send {
        let _ = query;
        let kind = self.kind();
        async move {
            Err(Error::Unsupported {
                courier: kind,
                operation: "rates",
            })
        }
    }

    /// COD collections and payouts.
    fn cod_report(&self, query: &CodQuery) -> impl Future<Output = Result<Vec<CodRecord>>> + Send {
        let _ = query;
        let kind = self.kind();
        async move {
            Err(Error::Unsupported {
                courier: kind,
                operation: "COD reports",
            })
        }
    }
}
