//! One type for any configured courier.

use crate::courier::{Capabilities, Courier};
use crate::error::Result;
use crate::fake::FakeCourier;
use crate::model::{
    Booking, BookingRequest, City, CodQuery, CodRecord, CourierKind, Label, Rate, RateQuery,
    Tracking,
};

/// Any courier client, for code that picks the courier at runtime (per order,
/// per city, from settings).
#[derive(Debug)]
#[non_exhaustive]
#[allow(clippy::large_enum_variant)] // built once, held in an Arc
pub enum AnyCourier {
    /// TCS.
    #[cfg(feature = "tcs")]
    Tcs(crate::tcs::Client),
    /// Leopards.
    #[cfg(feature = "leopards")]
    Leopards(crate::leopards::Client),
    /// PostEx.
    #[cfg(feature = "postex")]
    PostEx(crate::postex::Client),
    /// Trax.
    #[cfg(feature = "trax")]
    Trax(crate::trax::Client),
    /// The test fake.
    Fake(FakeCourier),
}

macro_rules! each {
    ($self:ident, $c:ident => $e:expr) => {
        match $self {
            #[cfg(feature = "tcs")]
            AnyCourier::Tcs($c) => $e,
            #[cfg(feature = "leopards")]
            AnyCourier::Leopards($c) => $e,
            #[cfg(feature = "postex")]
            AnyCourier::PostEx($c) => $e,
            #[cfg(feature = "trax")]
            AnyCourier::Trax($c) => $e,
            AnyCourier::Fake($c) => $e,
        }
    };
}

impl Courier for AnyCourier {
    fn kind(&self) -> CourierKind {
        each!(self, c => c.kind())
    }
    fn capabilities(&self) -> Capabilities {
        each!(self, c => c.capabilities())
    }
    async fn book(&self, req: &BookingRequest) -> Result<Booking> {
        each!(self, c => c.book(req).await)
    }
    async fn book_bulk(&self, reqs: &[BookingRequest]) -> Result<Vec<Result<Booking>>> {
        each!(self, c => c.book_bulk(reqs).await)
    }
    async fn track(&self, tn: &str) -> Result<Tracking> {
        each!(self, c => c.track(tn).await)
    }
    async fn track_many(&self, tns: &[String]) -> Vec<Result<Tracking>> {
        each!(self, c => c.track_many(tns).await)
    }
    async fn label(&self, tn: &str) -> Result<Label> {
        each!(self, c => c.label(tn).await)
    }
    async fn cancel(&self, tn: &str) -> Result<()> {
        each!(self, c => c.cancel(tn).await)
    }
    async fn cities(&self) -> Result<Vec<City>> {
        each!(self, c => c.cities().await)
    }
    async fn rate(&self, q: &RateQuery) -> Result<Rate> {
        each!(self, c => c.rate(q).await)
    }
    async fn cod_report(&self, q: &CodQuery) -> Result<Vec<CodRecord>> {
        each!(self, c => c.cod_report(q).await)
    }
}
