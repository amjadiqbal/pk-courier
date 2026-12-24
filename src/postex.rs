//! PostEx merchant API (`postex` feature). **Beta.**
//!
//! PostEx publishes no API document publicly. This client follows the
//! open-source integrations and a probed OpenAPI description: base
//! `https://api.postex.pk/services/integration/api/order`, header `token`,
//! replies wrapped as `{statusCode, statusMessage, dist}`. No sandbox host is
//! known; [`Environment`] only labels the client. Cancel, invoice (label) and
//! payment-status paths are the least certain and are configurable through
//! [`Config::base_url`] and [`BookingRequest::extra`].

use std::fmt;
use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};

use crate::courier::{Capabilities, Courier};
use crate::error::{Error, Result};
use crate::http::{self, Http, Idempotent, RetryPolicy};
use crate::json;
use crate::model::{
    Booking, BookingRequest, City, CodQuery, CodRecord, CourierKind, Environment, Label, Tracking,
    TrackingEvent,
};
use crate::money::Paisa;
use crate::status::ShipmentStatus;

const KIND: CourierKind = CourierKind::PostEx;

/// PostEx settings.
#[derive(Clone)]
pub struct Config {
    /// Label only (PostEx has no known sandbox host).
    pub environment: Environment,
    /// Override the base.
    pub base_url: Option<String>,
    /// Merchant API token (`token` header).
    pub token: String,
    /// Pickup address code from your PostEx account (`pickupAddressCode`).
    pub pickup_address_code: Option<String>,
    /// `orderType`, `"Normal"` by default.
    pub order_type: String,
    /// Request timeout.
    pub timeout: Duration,
    /// Retries for reads.
    pub retry: RetryPolicy,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("postex::Config")
            .field("environment", &self.environment)
            .field("base_url", &self.base_url)
            .field("pickup_address_code", &self.pickup_address_code)
            .finish_non_exhaustive()
    }
}

impl Config {
    /// Required settings.
    pub fn new(environment: Environment, token: impl Into<String>) -> Self {
        Config {
            environment,
            base_url: None,
            token: token.into(),
            pickup_address_code: None,
            order_type: "Normal".into(),
            timeout: Duration::from_secs(30),
            retry: RetryPolicy::default(),
        }
    }

    /// The base in use.
    #[must_use]
    pub fn base(&self) -> &str {
        self.base_url
            .as_deref()
            .unwrap_or("https://api.postex.pk/services/integration/api/order")
    }
}

/// PostEx client.
pub struct Client {
    cfg: Config,
    http: Http,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("postex::Client")
            .field("cfg", &self.cfg)
            .finish_non_exhaustive()
    }
}

impl Client {
    /// A client.
    pub fn new(cfg: Config) -> Result<Self> {
        if cfg.token.trim().is_empty() {
            return Err(Error::Config("PostEx token is required".into()));
        }
        let http = Http::new(KIND, cfg.timeout, cfg.retry)?;
        Ok(Client { cfg, http })
    }

    /// The settings.
    #[must_use]
    pub fn config(&self) -> &Config {
        &self.cfg
    }

    async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        idem: Idempotent,
    ) -> Result<http::Reply> {
        let url = http::join(self.cfg.base(), path);
        let reply = self
            .http
            .send(
                || {
                    let rb = self
                        .http
                        .request(method.clone(), &url)
                        .header("token", &self.cfg.token);
                    match body {
                        Some(b) => rb.json(b),
                        None => rb,
                    }
                },
                idem,
            )
            .await?;
        http::ensure_success(KIND, &reply)?;
        Ok(reply)
    }

    async fn call_json(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        idem: Idempotent,
    ) -> Result<Value> {
        let reply = self.call(method, path, body, idem).await?;
        envelope(reply.json(KIND)?)
    }

    /// The `create-order` body.
    #[must_use]
    pub fn order_body(&self, req: &BookingRequest) -> Value {
        let c = &req.consignee;
        let mut b = json!({
            "orderRefNumber": req.order_ref,
            "invoicePayment": req.cod_amount.rupees(),
            "orderDetail": req.parcel.description,
            "customerName": c.name,
            "customerPhone": c.local_phone(),
            "deliveryAddress": c.address,
            "cityName": c.city,
            "invoiceDivision": 1,
            "items": req.parcel.pieces,
            "orderType": self.cfg.order_type,
            "transactionNotes": req.instructions.as_deref().unwrap_or(""),
        });
        if let Some(code) = &self.cfg.pickup_address_code {
            b["pickupAddressCode"] = Value::String(code.clone());
        }
        json::merge(b, &req.extra)
    }
}

fn envelope(v: Value) -> Result<Value> {
    let code = v.get("statusCode").and_then(json::as_string);
    match code.as_deref() {
        None | Some("200") => Ok(v),
        Some(c) => {
            let message = json::find_str(&v, &["statusMessage", "message"])
                .unwrap_or_else(|| format!("statusCode {c}"));
            if c == "401" || c == "403" {
                Err(Error::Auth {
                    courier: KIND,
                    message,
                })
            } else if c == "404" {
                Err(Error::NotFound {
                    courier: KIND,
                    message,
                })
            } else {
                Err(Error::Rejected {
                    courier: KIND,
                    code: Some(c.to_owned()),
                    message,
                })
            }
        }
    }
}

fn parse_tracking(tn: &str, v: Value) -> Tracking {
    let dist = v.get("dist").unwrap_or(&v);
    let events: Vec<TrackingEvent> = json::find_array(dist, &["transactionStatusHistory"])
        .iter()
        .filter_map(Value::as_object)
        .map(|o| {
            let raw = json::get_str(o, &["transactionStatusMessage", "transactionStatus"])
                .unwrap_or_default();
            TrackingEvent {
                at: json::get_str(o, &["modifiedDatetime", "createdDatetime"]),
                status: ShipmentStatus::from_courier(KIND, &raw),
                raw_status: raw,
                location: None,
            }
        })
        .collect();
    let raw_status = dist
        .as_object()
        .and_then(|o| json::get_str(o, &["transactionStatus", "orderStatus"]))
        .or_else(|| events.last().map(|e| e.raw_status.clone()))
        .unwrap_or_default();
    Tracking {
        courier: KIND,
        tracking_number: tn.to_owned(),
        status: ShipmentStatus::from_courier(KIND, &raw_status),
        raw_status,
        events,
        raw: v,
    }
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
        let body = self.order_body(req);
        let v = self
            .call_json(Method::POST, "v3/create-order", Some(&body), Idempotent::No)
            .await?;
        let tn = json::find_str(&v, &["trackingNumber"])
            .ok_or_else(|| Error::Decode(format!("PostEx reply has no trackingNumber: {v}")))?;
        Ok(Booking {
            courier: KIND,
            tracking_number: tn,
            order_ref: req.order_ref.clone(),
            label_url: None,
            raw: v,
        })
    }

    async fn track(&self, tracking_number: &str) -> Result<Tracking> {
        let v = self
            .call_json(
                Method::GET,
                &format!("v1/track-order/{tracking_number}"),
                None,
                Idempotent::Yes,
            )
            .await?;
        Ok(parse_tracking(tracking_number, v))
    }

    async fn label(&self, tracking_number: &str) -> Result<Label> {
        let reply = self
            .call(
                Method::GET,
                &format!("v1/get-invoice?trackingNumbers={tracking_number}"),
                None,
                Idempotent::Yes,
            )
            .await?;
        if reply.is_pdf() {
            return Ok(Label::Pdf(reply.body));
        }
        let v = envelope(reply.json(KIND)?)?;
        json::find_str(&v, &["url", "invoiceUrl", "dist"])
            .filter(|u| u.starts_with("http"))
            .map(Label::Url)
            .ok_or_else(|| Error::Decode(format!("PostEx invoice reply has no PDF: {v}")))
    }

    async fn cancel(&self, tracking_number: &str) -> Result<()> {
        let body = json!({ "trackingNumber": tracking_number });
        self.call_json(Method::PUT, "v1/cancel-order", Some(&body), Idempotent::No)
            .await
            .map(|_| ())
    }

    async fn cities(&self) -> Result<Vec<City>> {
        let v = self
            .call_json(
                Method::GET,
                "v2/get-operational-city",
                None,
                Idempotent::Yes,
            )
            .await?;
        Ok(json::find_array(&v, &["dist"])
            .iter()
            .filter_map(|c| match c {
                Value::String(s) => Some(City {
                    id: s.clone(),
                    name: s.clone(),
                }),
                Value::Object(o) => {
                    let name = json::get_str(o, &["operationalCityName", "cityName", "name"])?;
                    Some(City {
                        id: json::get_str(o, &["cityId", "id"]).unwrap_or_else(|| name.clone()),
                        name,
                    })
                }
                _ => None,
            })
            .collect())
    }

    async fn cod_report(&self, q: &CodQuery) -> Result<Vec<CodRecord>> {
        let CodQuery::TrackingNumbers(tns) = q else {
            return Err(Error::Unsupported {
                courier: KIND,
                operation: "COD reports by date or invoice",
            });
        };
        let mut out = Vec::new();
        for tn in tns {
            let v = self
                .call_json(
                    Method::GET,
                    &format!("v1/payment-status/{tn}"),
                    None,
                    Idempotent::Yes,
                )
                .await?;
            let d = v
                .get("dist")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            out.push(CodRecord {
                courier: KIND,
                tracking_number: tn.clone(),
                order_ref: json::get_str(&d, &["orderRefNumber"]),
                cod_amount: json::get(&d, &["invoicePayment", "codAmount"])
                    .and_then(Paisa::from_json),
                charges: json::get(&d, &["transactionFee", "deliveryCharges"])
                    .and_then(Paisa::from_json),
                paid: json::get(&d, &["settle", "isSettled", "settled"]).map(|s| {
                    matches!(s, Value::Bool(true))
                        || json::as_string(s)
                            .is_some_and(|t| t.eq_ignore_ascii_case("true") || t == "1")
                }),
                paid_on: json::get_str(&d, &["settlementDate", "upfrontPaymentDate"]),
                status: json::get_str(&d, &["transactionStatus"])
                    .map(|s| ShipmentStatus::from_courier(KIND, &s)),
                raw: Value::Object(d),
            });
        }
        Ok(out)
    }
}
