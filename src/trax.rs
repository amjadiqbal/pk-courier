//! Trax / Sonic API (`trax` feature). **Beta.**
//!
//! Follows the open-source integrations of Trax's v1.8 API document: live
//! `https://sonic.pk`, test `https://app.sonic.pk`, header
//! `Authorization: <api key>`. City ids come from [`Courier::cities`]; pass
//! them in [`Contact::city`](crate::Contact::city) (destination) and [`RateQuery`]. A pickup
//! address id from your Trax account is required for bookings.

use std::fmt;
use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};

use crate::courier::{Capabilities, Courier};
use crate::error::{Error, Result};
use crate::http::{self, Http, Idempotent, RetryPolicy};
use crate::json;
use crate::model::{
    Booking, BookingRequest, City, CodQuery, CodRecord, CourierKind, Environment, Label, Rate,
    RateQuery, Tracking, TrackingEvent,
};
use crate::money::Paisa;
use crate::status::ShipmentStatus;

const KIND: CourierKind = CourierKind::Trax;

/// Trax settings.
#[derive(Clone)]
pub struct Config {
    /// Test (`app.sonic.pk`) or live (`sonic.pk`).
    pub environment: Environment,
    /// Override the host.
    pub base_url: Option<String>,
    /// API key (`Authorization` header).
    pub api_key: String,
    /// `pickup_address_id` from your account.
    pub pickup_address_id: u64,
    /// `service_type_id` (1 regular, 2 replacement, 3 try & buy).
    pub service_type_id: u8,
    /// `shipping_mode_id` (1 by default).
    pub shipping_mode_id: u8,
    /// `payment_mode_id` (1 = COD by default).
    pub payment_mode_id: u8,
    /// `charges_mode_id` (2 by default; check your account).
    pub charges_mode_id: u8,
    /// Request timeout.
    pub timeout: Duration,
    /// Retries for reads.
    pub retry: RetryPolicy,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("trax::Config")
            .field("environment", &self.environment)
            .field("base_url", &self.base_url)
            .field("pickup_address_id", &self.pickup_address_id)
            .finish_non_exhaustive()
    }
}

impl Config {
    /// Required settings.
    pub fn new(
        environment: Environment,
        api_key: impl Into<String>,
        pickup_address_id: u64,
    ) -> Self {
        Config {
            environment,
            base_url: None,
            api_key: api_key.into(),
            pickup_address_id,
            service_type_id: 1,
            shipping_mode_id: 1,
            payment_mode_id: 1,
            charges_mode_id: 2,
            timeout: Duration::from_secs(30),
            retry: RetryPolicy::default(),
        }
    }

    /// The host in use.
    #[must_use]
    pub fn base(&self) -> &str {
        match (&self.base_url, self.environment) {
            (Some(b), _) => b,
            (None, Environment::Sandbox) => "https://app.sonic.pk",
            (None, Environment::Production) => "https://sonic.pk",
        }
    }
}

/// Trax client.
pub struct Client {
    cfg: Config,
    http: Http,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("trax::Client")
            .field("cfg", &self.cfg)
            .finish_non_exhaustive()
    }
}

impl Client {
    /// A client.
    pub fn new(cfg: Config) -> Result<Self> {
        if cfg.api_key.trim().is_empty() {
            return Err(Error::Config("Trax api_key is required".into()));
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
        query: &[(&str, &str)],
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
                        .header("Authorization", &self.cfg.api_key)
                        .query(query);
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
        query: &[(&str, &str)],
        body: Option<&Value>,
        idem: Idempotent,
    ) -> Result<Value> {
        let reply = self.call(method, path, query, body, idem).await?;
        envelope(reply.json(KIND)?)
    }

    /// The `/api/shipment/book` body.
    #[must_use]
    pub fn booking_body(&self, req: &BookingRequest) -> Value {
        let c = &req.consignee;
        let b = json!({
            "service_type_id": self.cfg.service_type_id,
            "pickup_address_id": self.cfg.pickup_address_id,
            "information_display": 1,
            "consignee_city_id": c.city,
            "consignee_name": c.name,
            "consignee_address": c.address,
            "consignee_phone_number_1": c.local_phone(),
            "consignee_email_address": c.email.as_deref().unwrap_or(""),
            "order_id": req.order_ref,
            "item_product_type_id": 1,
            "item_description": req.parcel.description,
            "item_quantity": req.parcel.pieces,
            "item_insurance": 0,
            "item_price": req.parcel.declared_value.unwrap_or(req.cod_amount).rupees(),
            "special_instructions": req.instructions.as_deref().unwrap_or(""),
            "estimated_weight": weight_kg(req.parcel.weight_grams),
            "shipping_mode_id": self.cfg.shipping_mode_id,
            "amount": req.cod_amount.rupees(),
            "payment_mode_id": self.cfg.payment_mode_id,
            "charges_mode_id": self.cfg.charges_mode_id,
            "pieces_quantity": req.parcel.pieces,
        });
        json::merge(b, &req.extra)
    }
}

fn weight_kg(grams: u32) -> Value {
    let s = format!("{}.{:03}", grams / 1000, grams % 1000);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    serde_json::from_str(s).unwrap_or(Value::from(grams / 1000))
}

/// Trax replies carry `status: 0` on success [inferred from integrations].
fn envelope(v: Value) -> Result<Value> {
    match v.get("status").and_then(json::as_string).as_deref() {
        None | Some("0") => Ok(v),
        Some(code) => {
            let message = json::find_str(&v, &["message", "errors", "error"])
                .unwrap_or_else(|| format!("status {code}"));
            Err(Error::Rejected {
                courier: KIND,
                code: Some(code.to_owned()),
                message,
            })
        }
    }
}

fn event(o: &serde_json::Map<String, Value>) -> TrackingEvent {
    let raw =
        json::get_str(o, &["status", "status_name", "message", "remarks"]).unwrap_or_default();
    TrackingEvent {
        at: json::get_str(o, &["date_time", "datetime", "date", "created_at"]),
        status: ShipmentStatus::from_courier(KIND, &raw),
        raw_status: raw,
        location: json::get_str(o, &["location", "city", "station"]),
    }
}

fn parse_tracking(tn: &str, v: Value) -> Tracking {
    let events: Vec<TrackingEvent> =
        json::find_array(&v, &["tracking_history", "history", "details", "statuses"])
            .iter()
            .filter_map(Value::as_object)
            .map(event)
            .collect();
    let raw_status = json::find_str(&v, &["current_status", "shipment_status", "status_name"])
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
            rates: true,
            cancel: true,
            cod_report: true,
            ..Capabilities::default()
        }
    }

    async fn book(&self, req: &BookingRequest) -> Result<Booking> {
        req.validate()?;
        let body = self.booking_body(req);
        let v = self
            .call_json(
                Method::POST,
                "/api/shipment/book",
                &[],
                Some(&body),
                Idempotent::No,
            )
            .await?;
        let tn = json::find_str(&v, &["tracking_number"])
            .ok_or_else(|| Error::Decode(format!("Trax reply has no tracking_number: {v}")))?;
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
                "/api/shipment/track",
                &[("tracking_number", tracking_number), ("type", "1")],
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
                "/api/shipment/air_waybill",
                &[("tracking_number", tracking_number), ("type", "0")],
                None,
                Idempotent::Yes,
            )
            .await?;
        if reply.is_pdf() {
            return Ok(Label::Pdf(reply.body));
        }
        let v = envelope(reply.json(KIND)?)?;
        Err(Error::Decode(format!(
            "Trax air waybill reply is not a PDF: {v}"
        )))
    }

    async fn cancel(&self, tracking_number: &str) -> Result<()> {
        let body = json!({ "tracking_number": tracking_number });
        self.call_json(
            Method::POST,
            "/api/shipment/cancel",
            &[],
            Some(&body),
            Idempotent::No,
        )
        .await
        .map(|_| ())
    }

    async fn cities(&self) -> Result<Vec<City>> {
        let v = self
            .call_json(Method::GET, "/api/cities", &[], None, Idempotent::Yes)
            .await?;
        Ok(json::find_array(&v, &["cities"])
            .iter()
            .filter_map(Value::as_object)
            .filter_map(|o| {
                Some(City {
                    id: json::get_str(o, &["id"])?,
                    name: json::get_str(o, &["name"]).unwrap_or_default(),
                })
            })
            .collect())
    }

    async fn rate(&self, q: &RateQuery) -> Result<Rate> {
        let body = json!({
            "service_type_id": self.cfg.service_type_id,
            "origin_city_id": q.origin_city,
            "destination_city_id": q.destination_city,
            "estimated_weight": weight_kg(q.weight_grams),
            "shipping_mode_id": self.cfg.shipping_mode_id,
            "amount": q.cod_amount.rupees(),
        });
        let v = self
            .call_json(
                Method::POST,
                "/api/charges_calculate",
                &[],
                Some(&body),
                Idempotent::Yes,
            )
            .await?;
        let charge = json::find_scalar(&v, &["total_charges", "charges", "total_amount"])
            .and_then(Paisa::from_json)
            .ok_or_else(|| Error::Decode(format!("no charge in Trax reply: {v}")))?;
        Ok(Rate {
            courier: KIND,
            charge,
            raw: v,
        })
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
                    "/api/shipment/payments",
                    &[("tracking_number", tn)],
                    None,
                    Idempotent::Yes,
                )
                .await?;
            out.push(CodRecord {
                courier: KIND,
                tracking_number: tn.clone(),
                order_ref: json::find_str(&v, &["order_id"]),
                cod_amount: json::find_scalar(&v, &["cod_amount", "amount"])
                    .and_then(Paisa::from_json),
                charges: json::find_scalar(&v, &["charges", "total_charges"])
                    .and_then(Paisa::from_json),
                paid: json::find_str(&v, &["payment_status"]).map(|s| {
                    s.to_ascii_lowercase().contains("paid")
                        && !s.to_ascii_lowercase().contains("unpaid")
                }),
                paid_on: json::find_str(&v, &["payment_date", "paid_at"]),
                status: None,
                raw: v,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_status() {
        assert!(envelope(json!({"status": 0, "tracking_number": "1"})).is_ok());
        assert!(matches!(
            envelope(json!({"status": 1, "message": "bad"})),
            Err(Error::Rejected { .. })
        ));
    }
}
