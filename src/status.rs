//! One shipment status model across couriers.

use serde::{Deserialize, Serialize};

use crate::model::CourierKind;

/// Normalised shipment status.
///
/// Each courier client maps its own status text here and also keeps the raw
/// text, so nothing is lost. Text no rule recognises becomes
/// [`ShipmentStatus::Unknown`] rather than a guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ShipmentStatus {
    /// Booked, not yet picked up.
    Booked,
    /// Collected from the shipper.
    PickedUp,
    /// Moving between facilities.
    InTransit,
    /// Delayed (weather, flight, force majeure).
    Delayed,
    /// With a rider for delivery.
    OutForDelivery,
    /// Waiting for the receiver to collect it.
    AwaitingCollection,
    /// A delivery attempt failed (not home, refused, wrong address).
    DeliveryFailed,
    /// Delivered.
    Delivered,
    /// On its way back to the shipper.
    ReturnInProgress,
    /// Returned to the shipper.
    Returned,
    /// Cancelled before pickup.
    Cancelled,
    /// Not recognised; check the raw status.
    Unknown,
}

impl ShipmentStatus {
    /// Delivered, returned or cancelled: no further changes expected.
    #[must_use]
    pub const fn is_final(self) -> bool {
        matches!(self, Self::Delivered | Self::Returned | Self::Cancelled)
    }

    /// Delivered.
    #[must_use]
    pub const fn is_delivered(self) -> bool {
        matches!(self, Self::Delivered)
    }

    /// Returning or returned (COD will not be collected).
    #[must_use]
    pub const fn is_return(self) -> bool {
        matches!(self, Self::ReturnInProgress | Self::Returned)
    }

    /// `snake_case` name, e.g. `out_for_delivery`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Booked => "booked",
            Self::PickedUp => "picked_up",
            Self::InTransit => "in_transit",
            Self::Delayed => "delayed",
            Self::OutForDelivery => "out_for_delivery",
            Self::AwaitingCollection => "awaiting_collection",
            Self::DeliveryFailed => "delivery_failed",
            Self::Delivered => "delivered",
            Self::ReturnInProgress => "return_in_progress",
            Self::Returned => "returned",
            Self::Cancelled => "cancelled",
            Self::Unknown => "unknown",
        }
    }

    /// Map a courier's raw status text or code.
    ///
    /// ```
    /// use pk_courier::{CourierKind, ShipmentStatus};
    /// assert_eq!(ShipmentStatus::from_courier(CourierKind::Tcs, "OK"), ShipmentStatus::Delivered);
    /// assert_eq!(ShipmentStatus::from_courier(CourierKind::Tcs, "RO"), ShipmentStatus::Returned);
    /// assert_eq!(ShipmentStatus::from_courier(CourierKind::Leopards, "Being Return"), ShipmentStatus::ReturnInProgress);
    /// assert_eq!(ShipmentStatus::from_courier(CourierKind::PostEx, "PostEx WareHouse"), ShipmentStatus::InTransit);
    /// assert_eq!(ShipmentStatus::from_courier(CourierKind::Trax, "something new"), ShipmentStatus::Unknown);
    /// ```
    #[must_use]
    pub fn from_courier(courier: CourierKind, raw: &str) -> Self {
        let t = raw.trim();
        // Exact codes first.
        if courier == CourierKind::Tcs {
            match t.to_ascii_uppercase().as_str() {
                "OK" => return Self::Delivered,
                "RO" => return Self::Returned,
                "SC" => return Self::AwaitingCollection,
                "DBC" | "DFC" | "DAE" | "DFM" => return Self::Delayed,
                _ => {}
            }
        }
        Self::from_text(t)
    }

    /// Keyword rules shared by every courier. Order matters: "return" beats
    /// "delivery", "out for return" is a return, "un-assigned" is not "assigned".
    #[must_use]
    pub fn from_text(raw: &str) -> Self {
        let s = raw.trim().to_ascii_lowercase().replace(['-', '_'], " ");
        let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
        let has = |w: &str| s.contains(w);
        if s.is_empty() {
            return Self::Unknown;
        }
        if has("cancel") || has("void") {
            return Self::Cancelled;
        }
        if has("returned") || has("return to origin") || has("return to shipper") || s == "rts" {
            return Self::Returned;
        }
        if has("return") || has("rto") {
            return Self::ReturnInProgress;
        }
        if has("undelivered")
            || has("not delivered")
            || has("attempt")
            || has("refused")
            || has("under review")
            || has("failed")
        {
            return Self::DeliveryFailed;
        }
        if has("delivered") {
            return Self::Delivered;
        }
        if has("out for delivery")
            || has("assigned to courier")
            || has("with rider")
            || has("on route")
        {
            return Self::OutForDelivery;
        }
        if has("awaiting receiver") || has("ready for collection") || has("collect from") {
            return Self::AwaitingCollection;
        }
        if has("delay") {
            return Self::Delayed;
        }
        if has("picked") || has("pickup done") || has("received at origin") {
            return Self::PickedUp;
        }
        if has("transit")
            || has("arrived")
            || has("dispatched")
            || has("warehouse")
            || has("facility")
            || has("en route")
            || has("hub")
            || has("station")
        {
            return Self::InTransit;
        }
        if has("book")
            || has("pickup request")
            || has("unbooked")
            || has("order created")
            || has("un assigned")
        {
            return Self::Booked;
        }
        Self::Unknown
    }
}

impl std::fmt::Display for ShipmentStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::ShipmentStatus as S;
    use super::*;

    #[test]
    fn documented_strings() {
        let cases: &[(CourierKind, &str, S)] = &[
            (CourierKind::Tcs, "Delivered", S::Delivered),
            (CourierKind::Tcs, "Shipment Delivered", S::Delivered),
            (
                CourierKind::Tcs,
                "Awaiting Receiver Collection",
                S::AwaitingCollection,
            ),
            (CourierKind::Tcs, "Out For Delivery", S::OutForDelivery),
            (CourierKind::Tcs, "Arrived at TCS Facility", S::InTransit),
            (CourierKind::Tcs, "Return To Origin", S::Returned),
            (CourierKind::Tcs, "DFC", S::Delayed),
            (CourierKind::Tcs, "Delay Beyond Our Control", S::Delayed),
            (CourierKind::Leopards, "Pickup Request not Send", S::Booked),
            (CourierKind::Leopards, "Pickup Request Sent", S::Booked),
            (CourierKind::Leopards, "Dispatched", S::InTransit),
            (CourierKind::Leopards, "Arrived at Station", S::InTransit),
            (
                CourierKind::Leopards,
                "Assigned to Courier",
                S::OutForDelivery,
            ),
            (CourierKind::Leopards, "Returned to shipper", S::Returned),
            (CourierKind::Leopards, "Being Return", S::ReturnInProgress),
            (CourierKind::Leopards, "Cancelled", S::Cancelled),
            (CourierKind::PostEx, "Unbooked", S::Booked),
            (CourierKind::PostEx, "Booked", S::Booked),
            (CourierKind::PostEx, "Un-Assigned By Me", S::Booked),
            (CourierKind::PostEx, "Picked By PostEx", S::PickedUp),
            (
                CourierKind::PostEx,
                "En-Route to PostEx warehouse",
                S::InTransit,
            ),
            (CourierKind::PostEx, "Out For Return", S::ReturnInProgress),
            (CourierKind::PostEx, "Attempted", S::DeliveryFailed),
            (
                CourierKind::PostEx,
                "Delivery Under Review",
                S::DeliveryFailed,
            ),
            (CourierKind::PostEx, "Returned", S::Returned),
            (CourierKind::Trax, "", S::Unknown),
            (CourierKind::Trax, "Expired", S::Unknown),
        ];
        for (c, raw, want) in cases {
            assert_eq!(S::from_courier(*c, raw), *want, "{c} {raw:?}");
        }
    }

    #[test]
    fn finality() {
        assert!(S::Delivered.is_final() && S::Returned.is_final() && S::Cancelled.is_final());
        assert!(!S::OutForDelivery.is_final());
        assert!(S::ReturnInProgress.is_return());
    }
}
