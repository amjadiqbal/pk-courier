//! The Laravel Rust provider and poller, in a real test application.
#![cfg(feature = "laravel")]

mod common;

use std::sync::{Arc, Mutex};

use laravel::container::Inject;
use laravel::event::Event;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use pk_courier::laravel::{Couriers, PkCourierServiceProvider, ShipmentStatusChanged, poll};
use pk_courier::{Courier, CourierKind, ShipmentStatus};

type Change = (Option<ShipmentStatus>, ShipmentStatus);

#[derive(Clone, Default)]
struct Seen(Arc<Mutex<Vec<Change>>>);

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(PkCourierServiceProvider::new());
        })
        .with_envs([
            ("PK_COURIER_ENV", "sandbox"),
            ("PK_COURIER_FAKE", "true"),
            ("PK_COURIER_SHIPPER_NAME", "Fake Shop"),
            ("PK_COURIER_SHIPPER_PHONE", "03001112222"),
            ("PK_COURIER_SHIPPER_ADDRESS", "Shop 4"),
            ("PK_COURIER_SHIPPER_CITY", "Lahore"),
            ("POSTEX_TOKEN", "fake-token"),
        ])
}

fn create() -> Application {
    configure()
        .with_services(|app| {
            app.singleton(async |_| Ok(Seen::default()));
        })
        .with_events(|events, _| {
            events.listen(
                |e: Event<ShipmentStatusChanged>, seen: Inject<Seen>| async move {
                    seen.0.lock().unwrap().push((e.from, e.to));
                },
            );
        })
        .create()
}

#[laravel::test(app = create)]
async fn couriers_resolve_and_poller_dispatches_changes(app: Application) {
    let couriers = app.resolve::<Couriers>().await;
    assert_eq!(
        couriers.kinds(),
        vec![CourierKind::PostEx, CourierKind::Fake]
    );
    assert!(couriers.get(CourierKind::Tcs).is_err());

    let fake = couriers.fake().unwrap();
    let b = fake.book(&common::order("ORD-1")).await.unwrap();
    let list = vec![
        (CourierKind::Fake, b.tracking_number.clone()),
        (CourierKind::Fake, "NOPE".to_owned()),
    ];

    let r = poll(&couriers, &list).await.unwrap();
    assert_eq!((r.checked, r.changed, r.errors.len()), (2, 1, 1));
    // Same status again: nothing dispatched.
    assert_eq!(poll(&couriers, &list).await.unwrap().changed, 0);

    fake.set_status(&b.tracking_number, ShipmentStatus::Delivered);
    assert_eq!(poll(&couriers, &list).await.unwrap().changed, 1);

    let seen = app.resolve::<Seen>().await;
    assert_eq!(
        *seen.0.lock().unwrap(),
        vec![
            (None, ShipmentStatus::Booked),
            (Some(ShipmentStatus::Booked), ShipmentStatus::Delivered)
        ]
    );
}

#[laravel::test]
async fn half_configured_courier_stops_boot() {
    let booted = configure()
        .with_envs([("TCS_CLIENT_ID", "only-this")])
        .create()
        .boot()
        .await;
    assert!(booted.is_err());
}

#[laravel::test]
async fn invalid_environment_stops_boot() {
    let booted = configure()
        .with_envs([("PK_COURIER_ENV", "prod-ish")])
        .create()
        .boot()
        .await;
    assert!(booted.is_err());
}
