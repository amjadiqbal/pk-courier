// Routes added to a fresh laravel/rust skeleton app by ci/consumer/setup.sh.
use laravel::prelude::*;
use pk_courier::laravel::{Couriers, poll};
use pk_courier::{BookingRequest, Contact, Courier, CourierKind, Label, Paisa, Parcel, ShipmentStatus};
use serde_json::json;

pub fn routes(route: &mut Router) {
    route.get("/courier/demo", demo);
}

async fn demo(couriers: Inject<Couriers>) -> laravel::Result<Json<serde_json::Value>> {
    let fake = couriers.get(CourierKind::Fake)?;
    let order = BookingRequest::new(
        "ORD-1001",
        Contact::new("Ayesha Khan", "+92 300 1234567", "House 12, DHA Phase 5", "Karachi"),
        Parcel::new(500, "T-shirt"),
        Paisa::from_rupees(2_499),
    );
    let b = fake.book(&order).await?;
    let label_ok = matches!(fake.label(&b.tracking_number).await?, Label::Pdf(ref p) if p.starts_with(b"%PDF"));
    let first = poll(&couriers, &[(CourierKind::Fake, b.tracking_number.clone())]).await?;
    couriers.fake().expect("fake enabled").set_status(&b.tracking_number, ShipmentStatus::Delivered);
    let second = poll(&couriers, &[(CourierKind::Fake, b.tracking_number.clone())]).await?;
    Ok(Json(json!({
        "tracking_number": b.tracking_number,
        "label_pdf": label_ok,
        "changes": first.changed + second.changed,
        "status": fake.track(&b.tracking_number).await?.status.as_str(),
        "configured": couriers.kinds().iter().map(|k| k.as_str()).collect::<Vec<_>>(),
    })))
}
