//! TCS against a mock server, using the request/response shapes of TCS's API User Guide v1.0.
//! Credentials are obviously fake.
#![cfg(feature = "tcs")]

mod common;

use pk_courier::{
    CodQuery, Courier, Environment, Error, Label, Paisa, RetryPolicy, ShipmentStatus, tcs,
};
use serde_json::{Value, json};
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn server() -> MockServer {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/auth/api/auth"))
        .and(body_partial_json(json!({"clientid": "fake-client", "clientsecret": "fake-secret"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "result": {"accessToken": "bearer-fake", "expiry": "2027-01-04T05:08:47Z", "userInformation": null},
            "status": true, "code": "0200"
        })))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/ecom/api/authentication/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "accesstoken": "access-fake", "expiry": "2027-01-04", "message": "success", "traceid": "t1"
        })))
        .mount(&s)
        .await;
    s
}

fn client(s: &MockServer) -> tcs::Client {
    let mut c = tcs::Config::new(
        Environment::Sandbox,
        "fake-client",
        "fake-secret",
        "fake-user",
        "fake-pass",
        "ACC-FAKE-1",
        "CC-FAKE",
        common::shipper(),
    );
    c.base_url = Some(s.uri());
    c.retry = RetryPolicy::none();
    tcs::Client::new(c).unwrap()
}

#[test]
fn hosts() {
    let c = tcs::Config::new(
        Environment::Production,
        "a",
        "b",
        "c",
        "d",
        "e",
        "f",
        common::shipper(),
    );
    assert_eq!(c.base(), "https://ociconnect.tcscourier.com");
}

#[tokio::test]
async fn books_with_documented_fields() {
    let s = server().await;
    Mock::given(method("POST"))
        .and(path("/ecom/api/booking/create"))
        .and(header("authorization", "Bearer bearer-fake"))
        .and(body_partial_json(json!({
            "accesstoken": "access-fake",
            "shipperinfo": {"tcsaccount": "ACC-FAKE-1", "cityname": "Lahore", "countrycode": "PK", "mobile": "03001112222"},
            "consigneeinfo": {"firstname": "Ayesha", "lastname": "Khan", "cityname": "Karachi", "mobile": "03001234567"},
            "shipmentinfo": {"costcentercode": "CC-FAKE", "referenceno": "ORD-1", "servicecode": "O", "currency": "PKR",
                              "codamount": 2499, "weightinkg": 1.25, "pieces": 1, "fragile": false}
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "consignmentNo": "779412326902", "responseCode": "200", "status": "Success", "message": "Booked"
        })))
        .expect(1)
        .mount(&s)
        .await;
    let b = client(&s).book(&common::order("ORD-1")).await.unwrap();
    assert_eq!(b.tracking_number, "779412326902");
}

#[tokio::test]
async fn refuses_cod_over_limit_before_sending() {
    let s = server().await;
    let mut o = common::order("ORD-2");
    o.cod_amount = Paisa::from_rupees(250_001);
    assert!(matches!(
        client(&s).book(&o).await,
        Err(Error::Validation(_))
    ));
}

#[tokio::test]
async fn booking_is_not_retried_on_server_error() {
    let s = server().await;
    Mock::given(method("POST"))
        .and(path("/ecom/api/booking/create"))
        .respond_with(ResponseTemplate::new(503))
        .expect(1)
        .mount(&s)
        .await;
    let mut cfg = client(&s).config().clone();
    cfg.retry = RetryPolicy {
        retries: 3,
        ..RetryPolicy::none()
    };
    let c = tcs::Client::new(cfg).unwrap();
    let e = c.book(&common::order("ORD-3")).await.unwrap_err();
    assert!(e.is_retryable());
}

#[tokio::test]
async fn tracking_is_retried() {
    let s = server().await;
    Mock::given(method("GET"))
        .and(path("/tracking/api/Tracking/GetDynamicTrackDetail"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/tracking/api/Tracking/GetDynamicTrackDetail"))
        .and(body_partial_json(json!({"consignee": ["779412326902"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "shipmentinfo": [{"consignmentno": "779412326902"}],
            "deliveryinfo": [{"consignmentno": "779412326902", "station": "KHI", "status": "Awaiting Receiver Collection", "code": "SC"}],
            "checkpoints": [{"consignmentno": "779412326902", "datetime": "Thursday Oct 17, 2024 12:58", "status": "Arrived at TCS Facility"}],
            "message": "SUCCESS", "traceid": "t"
        })))
        .mount(&s)
        .await;
    let mut cfg = client(&s).config().clone();
    cfg.retry = RetryPolicy {
        retries: 1,
        ..RetryPolicy::none()
    };
    let t = tcs::Client::new(cfg)
        .unwrap()
        .track("779412326902")
        .await
        .unwrap();
    assert_eq!(t.status, ShipmentStatus::AwaitingCollection);
    assert_eq!(t.raw_status, "Awaiting Receiver Collection");
}

#[tokio::test]
async fn expired_token_is_refreshed_once() {
    let s = server().await;
    Mock::given(method("GET"))
        .and(path("/ecom/api/setup/citylistbycountry"))
        .respond_with(ResponseTemplate::new(401))
        .up_to_n_times(1)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/ecom/api/setup/citylistbycountry"))
        .and(body_partial_json(json!({"countrycode": ["PK"]})))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"data": [{"citycode": "KHI", "cityname": "KARACHI"}]})),
        )
        .mount(&s)
        .await;
    let cities = client(&s).cities().await.unwrap();
    assert_eq!(cities[0].id, "KHI");
    assert_eq!(cities[0].name, "KARACHI");
}

#[tokio::test]
async fn label_pdf_and_missing_cn() {
    let s = server().await;
    Mock::given(method("GET"))
        .and(path("/ecom/api/print/label"))
        .and(body_partial_json(
            json!({"consignmentno": "99555303992", "shipperdetail": "true"}),
        ))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/pdf")
                .set_body_bytes(b"%PDF-1.4 fake".to_vec()),
        )
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/ecom/api/print/label"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"message": "CN not found", "url": "", "traceid": "t"})),
        )
        .mount(&s)
        .await;
    let c = client(&s);
    assert!(
        matches!(c.label("99555303992").await.unwrap(), Label::Pdf(b) if b.starts_with(b"%PDF"))
    );
    assert!(matches!(c.label("1").await, Err(Error::NotFound { .. })));
}

#[tokio::test]
async fn cancel_success_and_failure() {
    let s = server().await;
    Mock::given(method("POST"))
        .and(path("/ecom/api/booking/cancel"))
        .and(body_partial_json(
            json!({"consignmentNumber": "173000008151", "accesstoken": "access-fake"}),
        ))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"message": "SUCCESS", "traceid": "t"})),
        )
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/ecom/api/booking/cancel"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"message": "Failure: No Record Founds", "traceid": "t"})),
        )
        .mount(&s)
        .await;
    let c = client(&s);
    c.cancel("173000008151").await.unwrap();
    assert!(matches!(c.cancel("0").await, Err(Error::NotFound { .. })));
}

#[tokio::test]
async fn cod_report_by_date() {
    let s = server().await;
    Mock::given(method("GET"))
        .and(path("/ecom/api/Payment/detail"))
        .and(body_partial_json(json!({"customerno": "ACC-FAKE-1", "fromdate": "2024-09-01", "todate": "2024-09-30"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"detail": [
            {"booking date": "2024-09-08", "cn by courier": "779416038409", "cn status": "OK", "order no": "ORD-9",
             "payment status": "Y", "amount paid": "2,500", "parcel weight": "0.5", "city": "LAHORE",
             "delivery charges": 180, "delivery date": "2024-09-09", "payment date": "2024-09-15"},
            {"booking date": "2024-09-08", "cn by courier": "779416038410", "cn status": "RO", "order no": "ORD-10",
             "payment status": "N", "amount paid": 0, "delivery charges": 180}
        ]})))
        .mount(&s)
        .await;
    let r = client(&s)
        .cod_report(&CodQuery::DateRange {
            from: "2024-09-01".into(),
            to: "2024-09-30".into(),
        })
        .await
        .unwrap();
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].cod_amount, Some(Paisa::from_rupees(2500)));
    assert_eq!(r[0].paid, Some(true));
    assert_eq!(r[1].status, Some(ShipmentStatus::Returned));
    let _: &Value = &r[0].raw;
}
