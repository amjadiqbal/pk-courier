//! Requests and responses shared by every courier.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::money::Paisa;
use crate::status::ShipmentStatus;

/// Which courier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum CourierKind {
    /// TCS.
    Tcs,
    /// Leopards Courier.
    Leopards,
    /// PostEx.
    PostEx,
    /// Trax / Sonic.
    Trax,
    /// [`crate::fake::FakeCourier`].
    Fake,
}

impl CourierKind {
    /// Lowercase id: `tcs`, `leopards`, `postex`, `trax`, `fake`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            CourierKind::Tcs => "tcs",
            CourierKind::Leopards => "leopards",
            CourierKind::PostEx => "postex",
            CourierKind::Trax => "trax",
            CourierKind::Fake => "fake",
        }
    }

    /// Parse the lowercase id (case-insensitive).
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "tcs" => Ok(CourierKind::Tcs),
            "leopards" | "lcs" => Ok(CourierKind::Leopards),
            "postex" => Ok(CourierKind::PostEx),
            "trax" | "sonic" => Ok(CourierKind::Trax),
            "fake" => Ok(CourierKind::Fake),
            other => Err(Error::Config(format!("unknown courier {other:?}"))),
        }
    }
}

impl fmt::Display for CourierKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CourierKind::Tcs => "TCS",
            CourierKind::Leopards => "Leopards",
            CourierKind::PostEx => "PostEx",
            CourierKind::Trax => "Trax",
            CourierKind::Fake => "FakeCourier",
        })
    }
}

/// Sandbox (staging / UAT) or production hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Environment {
    /// The courier's test host.
    #[default]
    Sandbox,
    /// Live.
    Production,
}

impl Environment {
    /// `sandbox`/`staging`/`test`/`uat` or `production`/`live`.
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "sandbox" | "staging" | "test" | "uat" => Ok(Environment::Sandbox),
            "production" | "live" => Ok(Environment::Production),
            other => Err(Error::Config(format!(
                "environment must be sandbox or production, not {other:?}"
            ))),
        }
    }
}

/// A person and address: the consignee (receiver) or the shipper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contact {
    /// Full name.
    pub name: String,
    /// Mobile number, e.g. `03001234567`.
    pub phone: String,
    /// Street address.
    pub address: String,
    /// City. Most couriers take the city **name**; Leopards and Trax need
    /// their own city id (see [`crate::Courier::cities`]).
    pub city: String,
    /// E-mail, if any.
    pub email: Option<String>,
}

impl Contact {
    /// A contact without e-mail.
    pub fn new(
        name: impl Into<String>,
        phone: impl Into<String>,
        address: impl Into<String>,
        city: impl Into<String>,
    ) -> Self {
        Contact {
            name: name.into(),
            phone: phone.into(),
            address: address.into(),
            city: city.into(),
            email: None,
        }
    }

    /// Set the e-mail.
    #[must_use]
    pub fn email(mut self, email: impl Into<String>) -> Self {
        self.email = Some(email.into());
        self
    }

    /// The phone with spaces, dashes and a `+92`/`92` prefix normalised to
    /// `03xxxxxxxxx`.
    #[must_use]
    pub fn local_phone(&self) -> String {
        let digits: String = self.phone.chars().filter(char::is_ascii_digit).collect();
        if let Some(rest) = digits.strip_prefix("92").filter(|r| r.len() == 10) {
            format!("0{rest}")
        } else {
            digits
        }
    }
}

/// What is being shipped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parcel {
    /// Weight in grams.
    pub weight_grams: u32,
    /// Number of pieces.
    pub pieces: u16,
    /// Contents, e.g. `"2 shirts"`.
    pub description: String,
    /// Declared value, if different from the COD amount.
    pub declared_value: Option<Paisa>,
    /// Handle with care.
    pub fragile: bool,
}

impl Parcel {
    /// One piece.
    pub fn new(weight_grams: u32, description: impl Into<String>) -> Self {
        Parcel {
            weight_grams,
            pieces: 1,
            description: description.into(),
            declared_value: None,
            fragile: false,
        }
    }

    /// Weight in kilograms as a decimal string with up to 3 places, e.g. `"0.5"`.
    #[must_use]
    pub fn weight_kg_string(&self) -> String {
        let g = self.weight_grams;
        let s = format!("{}.{:03}", g / 1000, g % 1000);
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

/// A shipment to book.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BookingRequest {
    /// Your order reference. Sent to the courier, and used by
    /// [`crate::fake::FakeCourier`] to refuse double bookings.
    pub order_ref: String,
    /// The receiver.
    pub consignee: Contact,
    /// The sender, if not the one in the client's config.
    pub shipper: Option<Contact>,
    /// The parcel.
    pub parcel: Parcel,
    /// Cash to collect on delivery. `Paisa::ZERO` for prepaid orders.
    pub cod_amount: Paisa,
    /// Special instructions for the rider.
    pub instructions: Option<String>,
    /// Origin city (name or courier id), when the courier needs one and it's
    /// not in the client's config.
    pub origin_city: Option<String>,
    /// Extra fields merged into the courier's request body, overriding ours.
    /// Use it for courier options this crate doesn't model, or when a field
    /// name turns out to differ on your account (see "Known unknowns").
    pub extra: BTreeMap<String, Value>,
}

impl BookingRequest {
    /// A booking with the required fields.
    pub fn new(
        order_ref: impl Into<String>,
        consignee: Contact,
        parcel: Parcel,
        cod_amount: Paisa,
    ) -> Self {
        BookingRequest {
            order_ref: order_ref.into(),
            consignee,
            shipper: None,
            parcel,
            cod_amount,
            instructions: None,
            origin_city: None,
            extra: BTreeMap::new(),
        }
    }

    /// Set special instructions.
    #[must_use]
    pub fn instructions(mut self, text: impl Into<String>) -> Self {
        self.instructions = Some(text.into());
        self
    }

    /// Add a raw field to the courier request body.
    #[must_use]
    pub fn extra(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.extra.insert(key.into(), value.into());
        self
    }

    /// Checks shared by every courier.
    pub fn validate(&self) -> Result<()> {
        let bad = |m: &str| Err(Error::Validation(m.to_owned()));
        if self.order_ref.trim().is_empty() {
            return bad("order_ref is empty");
        }
        if self.consignee.name.trim().is_empty() {
            return bad("consignee name is empty");
        }
        if self.consignee.address.trim().is_empty() {
            return bad("consignee address is empty");
        }
        if self.consignee.city.trim().is_empty() {
            return bad("consignee city is empty");
        }
        let phone = self.consignee.local_phone();
        if phone.len() < 10 || phone.len() > 13 {
            return bad("consignee phone must be a Pakistani number like 03001234567");
        }
        if self.parcel.weight_grams == 0 {
            return bad("parcel weight is zero");
        }
        if self.parcel.pieces == 0 {
            return bad("parcel pieces is zero");
        }
        Ok(())
    }
}

/// A booked shipment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Booking {
    /// Which courier.
    pub courier: CourierKind,
    /// The consignment / tracking number.
    pub tracking_number: String,
    /// Your order reference.
    pub order_ref: String,
    /// A label/slip URL when the courier returns one.
    pub label_url: Option<String>,
    /// The courier's full response.
    pub raw: Value,
}

/// One tracking event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackingEvent {
    /// When, as the courier wrote it (formats differ per courier).
    pub at: Option<String>,
    /// Normalised status.
    pub status: ShipmentStatus,
    /// The courier's own text.
    pub raw_status: String,
    /// Station or city, if given.
    pub location: Option<String>,
}

/// The tracking state of one shipment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tracking {
    /// Which courier.
    pub courier: CourierKind,
    /// Consignment number.
    pub tracking_number: String,
    /// Current normalised status.
    pub status: ShipmentStatus,
    /// The courier's own current status text.
    pub raw_status: String,
    /// History, oldest first where the courier says so.
    pub events: Vec<TrackingEvent>,
    /// The courier's full response.
    pub raw: Value,
}

/// An airway bill / label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Label {
    /// PDF bytes.
    Pdf(Vec<u8>),
    /// A URL to the label.
    Url(String),
}

/// A city the courier serves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct City {
    /// The courier's id or code (the name again when it has none).
    pub id: String,
    /// Name.
    pub name: String,
}

/// What to price.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RateQuery {
    /// Origin city (name or courier id).
    pub origin_city: String,
    /// Destination city (name or courier id).
    pub destination_city: String,
    /// Weight in grams.
    pub weight_grams: u32,
    /// COD amount.
    pub cod_amount: Paisa,
}

/// A price.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rate {
    /// Which courier.
    pub courier: CourierKind,
    /// Total delivery charge.
    pub charge: Paisa,
    /// The courier's full response.
    pub raw: Value,
}

/// Which COD records to fetch. Couriers support different ones; the rest
/// return [`Error::Unsupported`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum CodQuery {
    /// By booking/payment date range, `YYYY-MM-DD` inclusive.
    DateRange {
        /// From.
        from: String,
        /// To.
        to: String,
    },
    /// For these consignments.
    TrackingNumbers(Vec<String>),
    /// One payment invoice / settlement number.
    Invoice(String),
}

/// One shipment's cash-on-delivery state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CodRecord {
    /// Which courier.
    pub courier: CourierKind,
    /// Consignment number.
    pub tracking_number: String,
    /// Your order reference, if returned.
    pub order_ref: Option<String>,
    /// Amount collected (or to collect).
    pub cod_amount: Option<Paisa>,
    /// Courier charges deducted.
    pub charges: Option<Paisa>,
    /// Whether the courier has paid it out to you.
    pub paid: Option<bool>,
    /// Payment date, as the courier wrote it.
    pub paid_on: Option<String>,
    /// Shipment status, if returned.
    pub status: Option<ShipmentStatus>,
    /// The courier's record.
    pub raw: Value,
}
