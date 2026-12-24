//! TCS, through the OCI Connect ECOM API (`tcs` feature).
//!
//! Built from TCS's official *API User Guide v1.0* (`COD-API-UserManual.pdf`).
//! Hosts: sandbox `https://devconnect.tcscourier.com`, production
//! `https://ociconnect.tcscourier.com` (production access after TCS's UAT).
//!
//! TCS uses two credentials: `clientid`/`clientsecret` for the bearer token,
//! and `username`/`password` for the `accesstoken` that booking calls also
//! carry in the body. Both are fetched and cached by the client.
//!
//! Many TCS "GET" endpoints take a JSON body; this client sends one.
//! TCS has no rates API and no webhooks: poll [`Courier::track`].
//!
//! ```no_run
//! # async fn run() -> pk_courier::Result<()> {
//! use pk_courier::{tcs, Contact, Courier, Environment};
//! let shipper = Contact::new("My Shop", "03001234567", "Shop 4, Main Boulevard", "Lahore");
//! let tcs = tcs::Client::new(tcs::Config::new(
//!     Environment::Sandbox, "client-id", "client-secret", "username", "password",
//!     "TCS-ACCOUNT-NO", "COST-CENTER", shipper,
//! ))?;
//! let t = tcs.track("779412326902").await?;
//! println!("{} ({})", t.status, t.raw_status);
//! # Ok(()) }
//! ```

use std::fmt;
use std::time::{Duration, Instant};

use reqwest::Method;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::courier::{Capabilities, Courier};
use crate::error::{Error, Result};
use crate::http::{self, Http, Idempotent, RetryPolicy};
use crate::json;
use crate::model::{
    Booking, BookingRequest, City, CodQuery, CodRecord, Contact, CourierKind, Environment, Label,
    Tracking, TrackingEvent,
};
use crate::money::Paisa;
use crate::status::ShipmentStatus;

const KIND: CourierKind = CourierKind::Tcs;
/// Tokens are refreshed after this long even if TCS says they live longer.
const TOKEN_MAX_AGE: Duration = Duration::from_secs(50 * 60);

/// TCS settings.
#[derive(Clone)]
pub struct Config {
    /// Sandbox or production.
    pub environment: Environment,
    /// Override the host (e.g. if TCS gives you a different one).
    pub base_url: Option<String>,
    /// `clientid` for `/auth/api/auth`.
    pub client_id: String,
    /// `clientsecret`.
    pub client_secret: String,
    /// ECOM `username` for `/ecom/api/authentication/token`.
    pub username: String,
    /// ECOM `password`.
    pub password: String,
    /// Your TCS account number (`tcsaccount`).
    pub account_no: String,
    /// Cost centre code (`costcentercode`).
    pub cost_center_code: String,
    /// Customer number for payment reports (`customerno`); defaults to the account number.
    pub customer_no: Option<String>,
    /// Default shipper (pickup) details.
    pub shipper: Contact,
    /// Service code, `"O"` (overnight) by default.
    pub service_code: String,
    /// Request timeout.
    pub timeout: Duration,
    /// Retries for reads.
    pub retry: RetryPolicy,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("tcs::Config")
            .field("environment", &self.environment)
            .field("base_url", &self.base_url)
            .field("client_id", &self.client_id)
            .field("username", &self.username)
            .field("account_no", &self.account_no)
            .field("cost_center_code", &self.cost_center_code)
            .finish_non_exhaustive()
    }
}

impl Config {
    /// All required settings.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        environment: Environment,
        client_id: impl Into<String>,
        client_secret: impl Into<String>,
        username: impl Into<String>,
        password: impl Into<String>,
        account_no: impl Into<String>,
        cost_center_code: impl Into<String>,
        shipper: Contact,
    ) -> Self {
        Config {
            environment,
            base_url: None,
            client_id: client_id.into(),
            client_secret: client_secret.into(),
            username: username.into(),
            password: password.into(),
            account_no: account_no.into(),
            cost_center_code: cost_center_code.into(),
            customer_no: None,
            shipper,
            service_code: "O".into(),
            timeout: Duration::from_secs(30),
            retry: RetryPolicy::default(),
        }
    }

    /// The host in use.
    #[must_use]
    pub fn base(&self) -> &str {
        match (&self.base_url, self.environment) {
            (Some(b), _) => b,
            (None, Environment::Sandbox) => "https://devconnect.tcscourier.com",
            (None, Environment::Production) => "https://ociconnect.tcscourier.com",
        }
    }
}

#[derive(Clone)]
struct Token {
    value: String,
    at: Instant,
}

/// TCS client.
pub struct Client {
    cfg: Config,
    http: Http,
    bearer: Mutex<Option<Token>>,
    access: Mutex<Option<Token>>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("tcs::Client")
            .field("cfg", &self.cfg)
            .finish_non_exhaustive()
    }
}

impl Client {
    /// A client. Fails only on an invalid config.
    pub fn new(cfg: Config) -> Result<Self> {
        for (v, n) in [
            (&cfg.client_id, "client_id"),
            (&cfg.client_secret, "client_secret"),
            (&cfg.username, "username"),
            (&cfg.password, "password"),
            (&cfg.account_no, "account_no"),
            (&cfg.cost_center_code, "cost_center_code"),
        ] {
            if v.trim().is_empty() {
                return Err(Error::Config(format!("TCS {n} is empty")));
            }
        }
        let http = Http::new(KIND, cfg.timeout, cfg.retry)?;
        Ok(Client {
            cfg,
            http,
            bearer: Mutex::new(None),
            access: Mutex::new(None),
        })
    }

    /// The settings.
    #[must_use]
    pub fn config(&self) -> &Config {
        &self.cfg
    }

    fn url(&self, path: &str) -> String {
        http::join(self.cfg.base(), path)
    }

    async fn token(&self, slot: &Mutex<Option<Token>>, fetch: bool) -> Result<String> {
        let mut g = slot.lock().await;
        if let Some(t) = g.as_ref().filter(|t| t.at.elapsed() < TOKEN_MAX_AGE) {
            return Ok(t.value.clone());
        }
        let value = if fetch {
            self.fetch_bearer().await?
        } else {
            self.fetch_access().await?
        };
        *g = Some(Token {
            value: value.clone(),
            at: Instant::now(),
        });
        Ok(value)
    }

    async fn fetch_bearer(&self) -> Result<String> {
        let body =
            json!({ "clientid": self.cfg.client_id, "clientsecret": self.cfg.client_secret });
        let url = self.url("/auth/api/auth");
        let reply = self
            .http
            .send(
                || self.http.request(Method::GET, &url).json(&body),
                Idempotent::Yes,
            )
            .await?;
        http::ensure_success(KIND, &reply)?;
        let v = reply.json(KIND)?;
        if v.get("status").and_then(Value::as_bool) == Some(false) {
            return Err(Error::Auth {
                courier: KIND,
                message: json::find_str(&v, &["code"]).unwrap_or_default(),
            });
        }
        json::find_str(&v, &["accessToken"]).ok_or_else(|| Error::Auth {
            courier: KIND,
            message: "no accessToken in /auth/api/auth reply".into(),
        })
    }

    async fn fetch_access(&self) -> Result<String> {
        let body = json!({ "username": self.cfg.username, "password": self.cfg.password });
        let url = self.url("/ecom/api/authentication/token");
        let reply = self
            .http
            .send(
                || self.http.request(Method::GET, &url).json(&body),
                Idempotent::Yes,
            )
            .await?;
        http::ensure_success(KIND, &reply)?;
        let v = reply.json(KIND)?;
        json::find_str(&v, &["accesstoken", "accessToken"]).ok_or_else(|| Error::Auth {
            courier: KIND,
            message: json::find_str(&v, &["message"]).unwrap_or_else(|| "no accesstoken".into()),
        })
    }

    /// Call an endpoint with the bearer header; `with_access` also puts
    /// `accesstoken` in the body. A 401 refreshes the tokens and tries once more
    /// (safe even for bookings: a refused token means nothing was booked).
    async fn call(
        &self,
        method: Method,
        path: &str,
        mut body: Value,
        with_access: bool,
        idem: Idempotent,
    ) -> Result<http::Reply> {
        let url = self.url(path);
        for attempt in 0..2 {
            let bearer = self.token(&self.bearer, true).await?;
            if with_access {
                let access = self.token(&self.access, false).await?;
                body["accesstoken"] = Value::String(access);
            }
            let res = self
                .http
                .send(
                    || {
                        self.http
                            .request(method.clone(), &url)
                            .bearer_auth(&bearer)
                            .json(&body)
                    },
                    idem,
                )
                .await;
            match res {
                Err(Error::Auth { .. }) if attempt == 0 => {
                    *self.bearer.lock().await = None;
                    *self.access.lock().await = None;
                }
                other => return other,
            }
        }
        unreachable!("loop returns on the second attempt")
    }

    async fn call_json(
        &self,
        method: Method,
        path: &str,
        body: Value,
        with_access: bool,
        idem: Idempotent,
    ) -> Result<Value> {
        let reply = self.call(method, path, body, with_access, idem).await?;
        http::ensure_success(KIND, &reply)?;
        reply.json(KIND)
    }

    /// The `/booking/create` body for a request (exposed for inspection and tests).
    #[must_use]
    pub fn booking_body(&self, req: &BookingRequest) -> Value {
        let s = req.shipper.as_ref().unwrap_or(&self.cfg.shipper);
        let c = &req.consignee;
        let (first, last) = split_name(&c.name);
        let declared = req.parcel.declared_value.unwrap_or(req.cod_amount);
        let body = json!({
            "consignmentno": "",
            "shipperinfo": {
                "tcsaccount": self.cfg.account_no,
                "shippername": s.name,
                "address1": s.address,
                "countrycode": "PK",
                "countryname": "Pakistan",
                "cityname": req.origin_city.as_deref().unwrap_or(&s.city),
                "mobile": s.local_phone(),
            },
            "consigneeinfo": {
                "firstname": first,
                "middlename": "",
                "lastname": last,
                "address1": c.address,
                "countrycode": "PK",
                "countryname": "Pakistan",
                "cityname": c.city,
                "email": c.email.as_deref().unwrap_or(""),
                "mobile": c.local_phone(),
            },
            "shipmentinfo": {
                "costcentercode": self.cfg.cost_center_code,
                "referenceno": req.order_ref,
                "contentdesc": req.parcel.description,
                "servicecode": self.cfg.service_code,
                "currency": "PKR",
                "codamount": req.cod_amount.rupees(),
                "declaredvalue": declared.rupees(),
                "weightinkg": weight_kg_tcs(req.parcel.weight_grams),
                "pieces": req.parcel.pieces,
                "remarks": req.instructions.as_deref().unwrap_or(""),
                "fragile": req.parcel.fragile,
                "items": [{
                    "description": req.parcel.description,
                    "quantity": req.parcel.pieces,
                    "weight": weight_kg_tcs(req.parcel.weight_grams),
                    "unitprice": declared.rupees(),
                }],
            },
        });
        json::merge(body, &req.extra)
    }

    /// TCS's runtime delivery status code list (`/ecom/setup/deliverystatuslist`).
    pub async fn delivery_status_list(&self) -> Result<Vec<(String, String)>> {
        let v = self
            .call_json(
                Method::GET,
                "/ecom/setup/deliverystatuslist",
                json!({}),
                true,
                Idempotent::Yes,
            )
            .await?;
        Ok(json::find_array(&v, &["detail", "data"])
            .iter()
            .filter_map(Value::as_object)
            .filter_map(|o| {
                Some((
                    json::get_str(o, &["statuscode"])?,
                    json::get_str(o, &["description"]).unwrap_or_default(),
                ))
            })
            .collect())
    }

    /// Book a reverse pickup (`/booking/reverse`) for a delivered consignment.
    pub async fn reverse_pickup(&self, consignment_no: &str, consignee_mobile: &str) -> Result<()> {
        let body = json!({
            "costcentercode": self.cfg.cost_center_code,
            "consignmentno": consignment_no,
            "consigneemobno": consignee_mobile,
        });
        let v = self
            .call_json(
                Method::POST,
                "/ecom/api/booking/reverse",
                body,
                true,
                Idempotent::No,
            )
            .await?;
        success_message(&v)
    }
}

fn success_message(v: &Value) -> Result<()> {
    let msg = json::find_str(v, &["message"]).unwrap_or_default();
    if msg.eq_ignore_ascii_case("success")
        || v.get("status").and_then(json::as_string).as_deref() == Some("true")
    {
        Ok(())
    } else if msg.to_ascii_lowercase().contains("no record")
        || msg.to_ascii_lowercase().contains("not found")
    {
        Err(Error::NotFound {
            courier: KIND,
            message: msg,
        })
    } else {
        Err(Error::Rejected {
            courier: KIND,
            code: None,
            message: msg,
        })
    }
}

fn split_name(name: &str) -> (String, String) {
    let name = name.trim();
    match name.rsplit_once(' ') {
        Some((f, l)) => (f.trim().to_owned(), l.trim().to_owned()),
        None => (name.to_owned(), String::new()),
    }
}

/// TCS wants at least 0.5 kg.
fn weight_kg_tcs(grams: u32) -> Value {
    let g = grams.max(500);
    let s = format!("{}.{:03}", g / 1000, g % 1000);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    serde_json::from_str(s).unwrap_or(Value::from(g / 1000))
}

fn parse_tracking(tn: &str, v: Value) -> Result<Tracking> {
    if json::find_str(&v, &["message"]).is_some_and(|m| m.eq_ignore_ascii_case("fail")) {
        return Err(Error::NotFound {
            courier: KIND,
            message: format!("consignment {tn}"),
        });
    }
    let delivery = json::find_array(&v, &["deliveryinfo"]);
    let checkpoints = json::find_array(&v, &["checkpoints"]);
    let mut events: Vec<TrackingEvent> = checkpoints
        .iter()
        .filter_map(Value::as_object)
        .map(|o| {
            let raw = json::get_str(o, &["status"]).unwrap_or_default();
            TrackingEvent {
                at: json::get_str(o, &["datetime"]),
                status: ShipmentStatus::from_courier(KIND, &raw),
                raw_status: raw,
                location: json::get_str(o, &["station"]),
            }
        })
        .collect();
    // Current: the latest delivery-info entry (code first, then text), else the latest checkpoint.
    let current = delivery
        .iter()
        .filter_map(Value::as_object)
        .next_back()
        .map(|o| {
            let code = json::get_str(o, &["code"]).unwrap_or_default();
            let text = json::get_str(o, &["status"]).unwrap_or_default();
            let by_code = ShipmentStatus::from_courier(KIND, &code);
            let st = if by_code == ShipmentStatus::Unknown {
                ShipmentStatus::from_courier(KIND, &text)
            } else {
                by_code
            };
            (st, if text.is_empty() { code } else { text })
        });
    let (status, raw_status) = match current {
        Some(c) => c,
        None => events
            .first()
            .map(|e| (e.status, e.raw_status.clone()))
            .unwrap_or((ShipmentStatus::Booked, "Booked".into())),
    };
    events.reverse(); // TCS lists newest first.
    Ok(Tracking {
        courier: KIND,
        tracking_number: tn.to_owned(),
        status,
        raw_status,
        events,
        raw: v,
    })
}

fn parse_cod(v: &Value) -> Vec<CodRecord> {
    json::find_array(v, &["detail", "data"])
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|o| {
            let tn = json::get_str(o, &["cn by courier", "cnsg_no", "consignmentno"])?;
            let status = json::get_str(o, &["cn status", "status"])
                .map(|s| ShipmentStatus::from_courier(KIND, &s));
            Some(CodRecord {
                courier: KIND,
                tracking_number: tn,
                order_ref: json::get_str(o, &["order no", "cust_ref", "referenceno"]),
                cod_amount: json::get(o, &["amount paid", "codamount"]).and_then(Paisa::from_json),
                charges: json::get(o, &["delivery charges", "courier_charges"])
                    .and_then(Paisa::from_json),
                paid: json::get_str(o, &["payment status"])
                    .map(|s| matches!(s.to_ascii_uppercase().as_str(), "Y" | "YES" | "PAID")),
                paid_on: json::get_str(o, &["payment date"]),
                status,
                raw: Value::Object(o.clone()),
            })
        })
        .collect()
}

impl Courier for Client {
    fn kind(&self) -> CourierKind {
        KIND
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            label: true,
            cancel: true,
            cod_report: true,
            ..Capabilities::default()
        }
    }

    async fn book(&self, req: &BookingRequest) -> Result<Booking> {
        req.validate()?;
        if req.cod_amount.rupees() > 250_000 {
            return Err(Error::Validation(
                "TCS accepts COD amounts up to Rs 250,000".into(),
            ));
        }
        if !req.cod_amount.is_whole_rupees() {
            return Err(Error::Validation("TCS takes COD in whole rupees".into()));
        }
        let v = self
            .call_json(
                Method::POST,
                "/ecom/api/booking/create",
                self.booking_body(req),
                true,
                Idempotent::No,
            )
            .await?;
        let cn = json::find_str(
            &v,
            &[
                "consignmentno",
                "consignmentNo",
                "consignmentNumber",
                "cn",
                "consignment #",
            ],
        );
        match cn {
            Some(tracking_number) => Ok(Booking {
                courier: KIND,
                tracking_number,
                order_ref: req.order_ref.clone(),
                label_url: None,
                raw: v,
            }),
            None => Err(Error::Rejected {
                courier: KIND,
                code: json::find_str(&v, &["responsecode", "code"]),
                message: json::find_str(&v, &["message", "status"])
                    .unwrap_or_else(|| v.to_string()),
            }),
        }
    }

    async fn track(&self, tracking_number: &str) -> Result<Tracking> {
        let body = json!({ "consignee": [tracking_number] });
        let v = self
            .call_json(
                Method::GET,
                "/tracking/api/Tracking/GetDynamicTrackDetail",
                body,
                false,
                Idempotent::Yes,
            )
            .await?;
        parse_tracking(tracking_number, v)
    }

    async fn label(&self, tracking_number: &str) -> Result<Label> {
        let body = json!({ "consignmentno": tracking_number, "shipperdetail": "true" });
        let reply = self
            .call(
                Method::GET,
                "/ecom/api/print/label",
                body,
                true,
                Idempotent::Yes,
            )
            .await?;
        http::ensure_success(KIND, &reply)?;
        if reply.is_pdf() {
            return Ok(Label::Pdf(reply.body));
        }
        let v = reply.json(KIND)?;
        if let Some(u) = json::find_str(&v, &["url"]) {
            return Ok(Label::Url(u));
        }
        Err(Error::NotFound {
            courier: KIND,
            message: json::find_str(&v, &["message"]).unwrap_or_else(|| "no label".into()),
        })
    }

    async fn cancel(&self, tracking_number: &str) -> Result<()> {
        let body = json!({ "consignmentNumber": tracking_number });
        let v = self
            .call_json(
                Method::POST,
                "/ecom/api/booking/cancel",
                body,
                true,
                Idempotent::No,
            )
            .await?;
        success_message(&v)
    }

    async fn cities(&self) -> Result<Vec<City>> {
        let body = json!({ "countrycode": ["PK"] });
        let v = self
            .call_json(
                Method::GET,
                "/ecom/api/setup/citylistbycountry",
                body,
                true,
                Idempotent::Yes,
            )
            .await?;
        Ok(json::find_array(&v, &["data"])
            .iter()
            .filter_map(Value::as_object)
            .filter_map(|o| {
                let name = json::get_str(o, &["cityname"])?;
                Some(City {
                    id: json::get_str(o, &["citycode"]).unwrap_or_else(|| name.clone()),
                    name,
                })
            })
            .collect())
    }

    async fn cod_report(&self, query: &CodQuery) -> Result<Vec<CodRecord>> {
        let customer = self
            .cfg
            .customer_no
            .clone()
            .unwrap_or_else(|| self.cfg.account_no.clone());
        match query {
            CodQuery::DateRange { from, to } => {
                let body = json!({ "customerno": customer, "fromdate": from, "todate": to });
                let v = self
                    .call_json(
                        Method::GET,
                        "/ecom/api/Payment/detail",
                        body,
                        true,
                        Idempotent::Yes,
                    )
                    .await?;
                Ok(parse_cod(&v))
            }
            CodQuery::TrackingNumbers(tns) => {
                let mut out = Vec::new();
                for tn in tns {
                    let body = json!({ "customerno": customer, "consignmentno": tn });
                    let v = self
                        .call_json(
                            Method::GET,
                            "/ecom/api/Payment/status",
                            body,
                            true,
                            Idempotent::Yes,
                        )
                        .await?;
                    out.extend(parse_cod(&v));
                }
                Ok(out)
            }
            CodQuery::Invoice(no) => {
                let body = json!({ "invoiceno": no });
                let v = self
                    .call_json(
                        Method::GET,
                        "/ecom/api/booking/paymentinvoice",
                        body,
                        true,
                        Idempotent::Yes,
                    )
                    .await?;
                Ok(parse_cod(&v))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weights() {
        assert_eq!(weight_kg_tcs(200), json!(0.5));
        assert_eq!(weight_kg_tcs(1250), json!(1.25));
        assert_eq!(weight_kg_tcs(3000), json!(3));
    }

    #[test]
    fn names() {
        assert_eq!(split_name("Ayesha Khan"), ("Ayesha".into(), "Khan".into()));
        assert_eq!(split_name("Bilal"), ("Bilal".into(), String::new()));
    }

    #[test]
    fn tracking_from_the_guide_example() {
        let v = json!({
            "shipmentinfo": [{"consignmentno": "779412326902", "origin": "KARACHI", "destination": "LAHORE"}],
            "deliveryinfo": [{"consignmentno": "779412326902", "station": "LHE", "datetime": "Thursday Oct 17, 2024 12:58", "recievedby": "SELF", "status": "Delivered", "code": "OK", "allowshow": "Y"}],
            "checkpoints": [
                {"consignmentno": "779412326902", "datetime": "Thursday Oct 17, 2024 12:58", "recievedby": "SELF", "status": "Shipment Delivered"},
                {"consignmentno": "779412326902", "datetime": "Thursday Oct 17, 2024 09:10", "recievedby": "", "status": "Out For Delivery"},
                {"consignmentno": "779412326902", "datetime": "Wednesday Oct 16, 2024 22:01", "recievedby": "", "status": "Arrived at TCS Facility"}
            ],
            "message": "SUCCESS",
            "traceid": "abc"
        });
        let t = parse_tracking("779412326902", v).unwrap();
        assert_eq!(t.status, ShipmentStatus::Delivered);
        assert_eq!(t.events.len(), 3);
        assert_eq!(t.events[0].status, ShipmentStatus::InTransit);
        assert_eq!(t.events[2].status, ShipmentStatus::Delivered);
    }

    #[test]
    fn tracking_fail_is_not_found() {
        let e = parse_tracking("1", json!({"message": "FAIL"})).unwrap_err();
        assert!(matches!(e, Error::NotFound { .. }));
    }

    #[test]
    fn cod_keys_with_spaces() {
        let v = json!({"detail": [{
            "booking date": "2024-09-08", "cn by courier": "779416038409", "cn status": "OK",
            "order no": "ORD-1", "payment status": "N", "amount paid": 2500,
            "delivery charges": "180.50", "payment date": ""
        }]});
        let r = parse_cod(&v);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].cod_amount, Some(Paisa::from_rupees(2500)));
        assert_eq!(r[0].charges, Some(Paisa::new(18050)));
        assert_eq!(r[0].paid, Some(false));
        assert_eq!(r[0].status, Some(ShipmentStatus::Delivered));
        assert_eq!(r[0].paid_on, None);
    }
}
