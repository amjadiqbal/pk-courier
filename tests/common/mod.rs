//! Shared test data.
#![allow(dead_code, missing_docs)]
use pk_courier::{BookingRequest, Contact, Paisa, Parcel};

pub fn shipper() -> Contact {
    Contact::new(
        "Fake Shop",
        "03001112222",
        "Shop 4, Main Boulevard",
        "Lahore",
    )
}

pub fn order(r: &str) -> BookingRequest {
    BookingRequest::new(
        r,
        Contact::new(
            "Ayesha Khan",
            "+92 300 1234567",
            "House 12, Street 4, DHA Phase 5",
            "Karachi",
        )
        .email("ayesha@example.com"),
        Parcel::new(1250, "2 shirts"),
        Paisa::from_rupees(2_499),
    )
    .instructions("Call before delivery")
}
