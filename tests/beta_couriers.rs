//! Leopards, PostEx and Trax against mock servers built from open-source
//! integrations (their docs aren't public). Credentials are obviously fake.
#![cfg(any(feature = "leopards", feature = "postex", feature = "trax"))]
#![allow(unused_imports)]

mod common;

use pk_courier::{
    CodQuery, Courier, Environment, Error, Label, Paisa, RateQuery, RetryPolicy, ShipmentStatus,
};
use serde_json::json;
use wiremock::matchers::{body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[cfg(feature = "leopards")]
mod leopards_api {
    use super::*;
    use pk_courier::leopards;

    fn client(s: &MockServer) -> leopards::Client {
        let mut c = leopards::Config::new(
            Environment::Sandbox,
            "fake-key",
            "fake-pass",
            common::shipper(),
        );
        c.base_url = Some(format!("{}/api/", s.uri()));
        c.retry = RetryPolicy::none();
        leopards::Client::new(c).unwrap()
    }

    #[tokio::test]
    async fn book_track_cancel() {
        let s = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/bookPacket/format/json/"))
            .and(body_partial_json(json!({
                "api_key": "fake-key", "api_password": "fake-pass",
                "booked_packet_weight": 1250, "booked_packet_no_piece": 1, "booked_packet_collect_amount": 2499,
                "booked_packet_order_id": "ORD-1", "origin_city": "self", "destination_city": "Karachi",
                "consignment_name_eng": "Ayesha Khan", "consignment_phone": "03001234567"
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "status": 1, "error": 0, "track_number": "KI7500001", "slip_link": "https://example.invalid/slip/KI7500001"
            })))
            .mount(&s)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/trackBookedPacket/format/json/"))
            .and(body_partial_json(
                json!({"track_numbers": "KI7500001,KI7500002"}),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "status": 1, "error": 0,
                "packet_list": [{
                    "track_number": "KI7500001", "booked_packet_status": "Being Return",
                    "Tracking Detail": [
                        {"Status": "Pickup Request Sent", "Activity_datetime": "2026-12-20 10:00"},
                        {"Status": "Arrived at Station", "Activity_datetime": "2026-12-21 08:00"}
                    ]
                }]
            })))
            .mount(&s)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/cancelBookedPackets/format/json/"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"status": 0, "error": "Packet already dispatched"})),
            )
            .mount(&s)
            .await;
        let c = client(&s);
        let b = c.book(&common::order("ORD-1")).await.unwrap();
        assert_eq!(b.tracking_number, "KI7500001");
        assert_eq!(
            b.label_url.as_deref(),
            Some("https://example.invalid/slip/KI7500001")
        );

        let t = c
            .track_many(&["KI7500001".into(), "KI7500002".into()])
            .await;
        let first = t[0].as_ref().unwrap();
        assert_eq!(first.status, ShipmentStatus::ReturnInProgress);
        assert_eq!(first.events.len(), 2);
        assert!(matches!(t[1], Err(Error::NotFound { .. })));

        let e = c.cancel("KI7500001").await.unwrap_err();
        assert!(matches!(e, Error::Rejected { ref message, .. } if message.contains("dispatched")));
    }

    #[tokio::test]
    async fn bulk_matches_rows_by_order_id() {
        let s = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/batchBookPacket/format/json/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "status": 1,
                "data": [
                    {"booked_packet_order_id": "B", "track_number": "KI2"},
                    {"booked_packet_order_id": "A", "track_number": "KI1"}
                ]
            })))
            .expect(1)
            .mount(&s)
            .await;
        let r = client(&s)
            .book_bulk(&[common::order("A"), common::order("B")])
            .await
            .unwrap();
        assert_eq!(r[0].as_ref().unwrap().tracking_number, "KI1");
        assert_eq!(r[1].as_ref().unwrap().tracking_number, "KI2");
    }

    #[tokio::test]
    async fn bad_key_is_auth_error() {
        let s = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/getAllCities/format/json/"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"status": 0, "error": "Invalid API Key or Password"})),
            )
            .mount(&s)
            .await;
        assert!(matches!(client(&s).cities().await, Err(Error::Auth { .. })));
    }
}

#[cfg(feature = "postex")]
mod postex_api {
    use super::*;
    use pk_courier::postex;

    fn client(s: &MockServer) -> postex::Client {
        let mut c = postex::Config::new(Environment::Production, "fake-token");
        c.base_url = Some(format!("{}/services/integration/api/order", s.uri()));
        c.pickup_address_code = Some("001".into());
        c.retry = RetryPolicy::none();
        postex::Client::new(c).unwrap()
    }

    #[tokio::test]
    async fn create_track_label_cod() {
        let s = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/services/integration/api/order/v3/create-order"))
            .and(header("token", "fake-token"))
            .and(body_partial_json(json!({
                "orderRefNumber": "ORD-1", "invoicePayment": 2499, "customerName": "Ayesha Khan",
                "customerPhone": "03001234567", "cityName": "Karachi", "orderType": "Normal", "pickupAddressCode": "001"
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "statusCode": "200", "statusMessage": "ORDER HAS BEEN CREATED", "dist": {"trackingNumber": "CX-FAKE-1"}
            })))
            .mount(&s)
            .await;
        Mock::given(method("GET"))
            .and(path("/services/integration/api/order/v1/track-order/CX-FAKE-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "statusCode": "200", "statusMessage": "SUCCESSFULLY OPERATED",
                "dist": {"trackingNumber": "CX-FAKE-1", "transactionStatus": "Out For Delivery",
                         "transactionStatusHistory": [
                             {"transactionStatusMessage": "Booked", "modifiedDatetime": "2026-12-20T10:00:00"},
                             {"transactionStatusMessage": "Out For Delivery", "modifiedDatetime": "2026-12-21T09:00:00"}]}
            })))
            .mount(&s)
            .await;
        Mock::given(method("GET"))
            .and(path("/services/integration/api/order/v1/get-invoice"))
            .and(query_param("trackingNumbers", "CX-FAKE-1"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"%PDF-1.7 fake".to_vec()))
            .mount(&s)
            .await;
        Mock::given(method("GET"))
            .and(path("/services/integration/api/order/v1/payment-status/CX-FAKE-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "statusCode": "200", "dist": {"orderRefNumber": "ORD-1", "invoicePayment": 2499, "settle": true, "transactionStatus": "Delivered"}
            })))
            .mount(&s)
            .await;
        let c = client(&s);
        let b = c.book(&common::order("ORD-1")).await.unwrap();
        assert_eq!(b.tracking_number, "CX-FAKE-1");
        let t = c.track("CX-FAKE-1").await.unwrap();
        assert_eq!(t.status, ShipmentStatus::OutForDelivery);
        assert_eq!(t.events.len(), 2);
        assert!(matches!(c.label("CX-FAKE-1").await.unwrap(), Label::Pdf(_)));
        let r = c
            .cod_report(&CodQuery::TrackingNumbers(vec!["CX-FAKE-1".into()]))
            .await
            .unwrap();
        assert_eq!(r[0].paid, Some(true));
        assert_eq!(r[0].cod_amount, Some(Paisa::from_rupees(2499)));
        assert_eq!(r[0].status, Some(ShipmentStatus::Delivered));
    }

    #[tokio::test]
    async fn envelope_error() {
        let s = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/services/integration/api/order/v3/create-order"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"statusCode": "400", "statusMessage": "INVALID CITY"})),
            )
            .mount(&s)
            .await;
        let e = client(&s).book(&common::order("ORD-2")).await.unwrap_err();
        assert!(matches!(e, Error::Rejected { code: Some(ref c), .. } if c == "400"));
        assert!(matches!(
            client(&s)
                .rate(&RateQuery {
                    origin_city: "Lahore".into(),
                    destination_city: "Karachi".into(),
                    weight_grams: 500,
                    cod_amount: Paisa::ZERO
                })
                .await,
            Err(Error::Unsupported { .. })
        ));
    }
}

#[cfg(feature = "trax")]
mod trax_api {
    use super::*;
    use pk_courier::trax;

    fn client(s: &MockServer) -> trax::Client {
        let mut c = trax::Config::new(Environment::Sandbox, "fake-trax-key", 42);
        c.base_url = Some(s.uri());
        c.retry = RetryPolicy::none();
        trax::Client::new(c).unwrap()
    }

    #[tokio::test]
    async fn book_rate_cities_label() {
        let s = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/shipment/book"))
            .and(header("authorization", "fake-trax-key"))
            .and(body_partial_json(json!({
                "service_type_id": 1, "pickup_address_id": 42, "consignee_city_id": "Karachi",
                "consignee_phone_number_1": "03001234567", "order_id": "ORD-1", "estimated_weight": 1.25, "amount": 2499
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"status": 0, "message": "Shipment booked", "tracking_number": 202612240001u64})))
            .mount(&s)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/charges_calculate"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                json!({"status": 0, "information": {"charges": {"total_charges": "245.50"}}}),
            ))
            .mount(&s)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/cities"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(
                    json!({"status": 0, "cities": [{"id": 202, "name": "Karachi"}]}),
                ),
            )
            .mount(&s)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/shipment/air_waybill"))
            .and(query_param("tracking_number", "202612240001"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("content-type", "application/pdf")
                    .set_body_bytes(b"%PDF fake".to_vec()),
            )
            .mount(&s)
            .await;
        let c = client(&s);
        let b = c.book(&common::order("ORD-1")).await.unwrap();
        assert_eq!(b.tracking_number, "202612240001");
        let r = c
            .rate(&RateQuery {
                origin_city: "202".into(),
                destination_city: "202".into(),
                weight_grams: 500,
                cod_amount: Paisa::ZERO,
            })
            .await
            .unwrap();
        assert_eq!(r.charge, Paisa::new(24_550));
        assert_eq!(c.cities().await.unwrap()[0].id, "202");
        assert!(matches!(
            c.label("202612240001").await.unwrap(),
            Label::Pdf(_)
        ));
    }

    #[tokio::test]
    async fn rejection() {
        let s = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/shipment/cancel"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"status": 1, "message": "Shipment cannot be cancelled"})),
            )
            .mount(&s)
            .await;
        assert!(matches!(
            client(&s).cancel("1").await,
            Err(Error::Rejected { .. })
        ));
    }
}

#[tokio::test]
async fn validation_happens_before_any_request() {
    let mut o = common::order("ORD-X");
    o.consignee.phone = "123".into();
    let fake = pk_courier::fake::FakeCourier::new();
    assert!(matches!(fake.book(&o).await, Err(Error::Validation(_))));
    assert!(fake.bookings().is_empty());
}
