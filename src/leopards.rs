//! Leopards Courier merchant API (`leopards` feature). **Beta.**
//!
//! Leopards gives its API document to merchants from the portal (*API
//! Management*); no public copy exists. This client follows the open-source
//! integrations: hosts `https://merchantapi.leopardscourier.com/api/` and
//! `https://merchantapistaging.leopardscourier.com/api/`, methods
//! `<name>/format/json/`, `api_key` + `api_password` in every body, and an
//! envelope with `status: 1` (ok) or `status: 0` + `error`.
//!
//! Cities are Leopards city **ids**: pass them in [`Contact::city`](crate::Contact::city) and
//! [`Config::origin_city`]. The booking response's `slip_link` becomes
//! [`Booking::label_url`].

use std::fmt;
use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};

use crate::courier::{Capabilities, Courier};
use crate::error::{Error, Result};
use crate::http::{self, Http, Idempotent, RetryPolicy};
use crate::json;
use crate::model::{
    Booking, BookingRequest, City, CodQuery, CodRecord, Contact, CourierKind, Environment, Rate,
    RateQuery, Tracking, TrackingEvent,
};
use crate::money::Paisa;
use crate::status::ShipmentStatus;

const KIND: CourierKind = CourierKind::Leopards;

/// Leopards settings.
#[derive(Clone)]
pub struct Config {
    /// Staging or production.
    pub environment: Environment,
    /// Override the API base (must end in `/api/` or similar).
    pub base_url: Option<String>,
    /// `api_key`.
    pub api_key: String,
    /// `api_password`.
    pub api_password: String,
    /// Default origin city id (`"self"` uses the account's city).
    pub origin_city: String,
    /// Default shipper.
    pub shipper: Contact,
    /// Request timeout.
    pub timeout: Duration,
    /// Retries for reads.
    pub retry: RetryPolicy,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("leopards::Config")
            .field("environment", &self.environment)
            .field("base_url", &self.base_url)
            .field("origin_city", &self.origin_city)
            .finish_non_exhaustive()
    }
}

impl Config {
    /// Required settings; origin city defaults to `"self"`.
    pub fn new(
        environment: Environment,
        api_key: impl Into<String>,
        api_password: impl Into<String>,
        shipper: Contact,
    ) -> Self {
        Config {
            environment,
            base_url: None,
            api_key: api_key.into(),
            api_password: api_password.into(),
            origin_city: "self".into(),
            shipper,
            timeout: Duration::from_secs(30),
            retry: RetryPolicy::default(),
        }
    }

    /// The API base in use.
    #[must_use]
    pub fn base(&self) -> &str {
        match (&self.base_url, self.environment) {
            (Some(b), _) => b,
            (None, Environment::Sandbox) => "https://merchantapistaging.leopardscourier.com/api/",
            (None, Environment::Production) => "https://merchantapi.leopardscourier.com/api/",
        }
    }
}

/// Leopards client.
pub struct Client {
    cfg: Config,
    http: Http,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("leopards::Client")
            .field("cfg", &self.cfg)
            .finish_non_exhaustive()
    }
}

impl Client {
    /// A client.
    pub fn new(cfg: Config) -> Result<Self> {
        if cfg.api_key.trim().is_empty() || cfg.api_password.trim().is_empty() {
            return Err(Error::Config(
                "Leopards api_key and api_password are required".into(),
            ));
        }
        let http = Http::new(KIND, cfg.timeout, cfg.retry)?;
        Ok(Client { cfg, http })
    }

    /// The settings.
    #[must_use]
    pub fn config(&self) -> &Config {
        &self.cfg
    }

    fn url(&self, method: &str) -> String {
        http::join(self.cfg.base(), &format!("{method}/format/json/"))
    }

    async fn post(&self, method: &str, mut body: Value, idem: Idempotent) -> Result<Value> {
        body["api_key"] = Value::String(self.cfg.api_key.clone());
        body["api_password"] = Value::String(self.cfg.api_password.clone());
        let url = self.url(method);
        let reply = self
            .http
            .send(|| self.http.request(Method::POST, &url).json(&body), idem)
            .await?;
        http::ensure_success(KIND, &reply)?;
        envelope(reply.json(KIND)?)
    }

    /// One packet's fields for `bookPacket` / `batchBookPacket`.
    #[must_use]
    pub fn packet(&self, req: &BookingRequest) -> Value {
        let s = req.shipper.as_ref().unwrap_or(&self.cfg.shipper);
        let c = &req.consignee;
        let p = json!({
            "booked_packet_weight": req.parcel.weight_grams,
            "booked_packet_no_piece": req.parcel.pieces,
            "booked_packet_collect_amount": req.cod_amount.rupees(),
            "booked_packet_order_id": req.order_ref,
            "origin_city": req.origin_city.as_deref().unwrap_or(&self.cfg.origin_city),
            "destination_city": c.city,
            "shipment_name_eng": s.name,
            "shipment_email": s.email.as_deref().unwrap_or(""),
            "shipment_phone": s.local_phone(),
            "shipment_address": s.address,
            "consignment_name_eng": c.name,
            "consignment_email": c.email.as_deref().unwrap_or(""),
            "consignment_phone": c.local_phone(),
            "consignment_address": c.address,
            "special_instructions": req.instructions.as_deref().unwrap_or(&req.parcel.description),
        });
        json::merge(p, &req.extra)
    }
}

fn envelope(v: Value) -> Result<Value> {
    let status = v.get("status").and_then(json::as_string);
    if status.as_deref() == Some("0") {
        let message =
            json::find_str(&v, &["error", "message"]).unwrap_or_else(|| "status 0".into());
        let lower = message.to_ascii_lowercase();
        if lower.contains("api key") || lower.contains("password") || lower.contains("unauthor") {
            return Err(Error::Auth {
                courier: KIND,
                message,
            });
        }
        return Err(Error::Rejected {
            courier: KIND,
            code: Some("0".into()),
            message,
        });
    }
    Ok(v)
}

fn booking(order_ref: &str, v: &Value) -> Result<Booking> {
    let tn = json::find_str(v, &["track_number", "cn_number", "tracking_number"])
        .ok_or_else(|| Error::Decode(format!("Leopards booking reply has no track_number: {v}")))?;
    Ok(Booking {
        courier: KIND,
        tracking_number: tn,
        order_ref: order_ref.to_owned(),
        label_url: json::find_str(v, &["slip_link"]),
        raw: v.clone(),
    })
}

fn parse_packet(o: &serde_json::Map<String, Value>) -> Option<Tracking> {
    let tn = json::get_str(o, &["track_number", "booked_packet_cn", "cn_number"])?;
    let raw_status = json::get_str(o, &["booked_packet_status", "status"]).unwrap_or_default();
    let events = json::get(
        o,
        &["Tracking Detail", "tracking_detail", "tracking_details"],
    )
    .and_then(Value::as_array)
    .map(|a| {
        a.iter()
            .filter_map(Value::as_object)
            .map(|e| {
                let raw = json::get_str(e, &["Status", "status", "Activity"]).unwrap_or_default();
                TrackingEvent {
                    at: json::get_str(
                        e,
                        &["Activity_datetime", "Activity_Date", "datetime", "date"],
                    ),
                    status: ShipmentStatus::from_courier(KIND, &raw),
                    raw_status: raw,
                    location: json::get_str(e, &["Location", "station", "city"]),
                }
            })
            .collect()
    })
    .unwrap_or_default();
    Some(Tracking {
        courier: KIND,
        tracking_number: tn,
        status: ShipmentStatus::from_courier(KIND, &raw_status),
        raw_status,
        events,
        raw: Value::Object(o.clone()),
    })
}

impl Courier for Client {
    fn kind(&self) -> CourierKind {
        KIND
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            bulk_booking: true,
            label: false,
            rates: true,
            cancel: true,
            cod_report: true,
            batch_tracking: true,
        }
    }

    async fn book(&self, req: &BookingRequest) -> Result<Booking> {
        req.validate()?;
        let v = self
            .post("bookPacket", self.packet(req), Idempotent::No)
            .await?;
        booking(&req.order_ref, &v)
    }

    async fn book_bulk(&self, reqs: &[BookingRequest]) -> Result<Vec<Result<Booking>>> {
        for r in reqs {
            r.validate()?;
        }
        let packets: Vec<Value> = reqs.iter().map(|r| self.packet(r)).collect();
        let v = self
            .post(
                "batchBookPacket",
                json!({ "packets": packets }),
                Idempotent::No,
            )
            .await?;
        let rows = json::find_array(&v, &["data", "packet_list", "packets"]);
        Ok(reqs
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let row = rows
                    .iter()
                    .find(|row| {
                        json::find_str(row, &["booked_packet_order_id", "order_id"]).as_deref()
                            == Some(r.order_ref.as_str())
                    })
                    .or_else(|| rows.get(i))
                    .ok_or_else(|| {
                        Error::Decode(format!("no batch result for order {}", r.order_ref))
                    })?;
                if let Some(err) = json::find_str(row, &["error"]) {
                    return Err(Error::Rejected {
                        courier: KIND,
                        code: None,
                        message: err,
                    });
                }
                booking(&r.order_ref, row)
            })
            .collect())
    }

    async fn track(&self, tracking_number: &str) -> Result<Tracking> {
        self.track_many(&[tracking_number.to_owned()])
            .await
            .into_iter()
            .next()
            .unwrap_or_else(|| {
                Err(Error::NotFound {
                    courier: KIND,
                    message: tracking_number.to_owned(),
                })
            })
    }

    async fn track_many(&self, tracking_numbers: &[String]) -> Vec<Result<Tracking>> {
        let body = json!({ "track_numbers": tracking_numbers.join(",") });
        let v = match self.post("trackBookedPacket", body, Idempotent::Yes).await {
            Ok(v) => v,
            Err(e) => {
                let msg = e.to_string();
                return tracking_numbers
                    .iter()
                    .map(|_| {
                        Err(Error::Rejected {
                            courier: KIND,
                            code: None,
                            message: msg.clone(),
                        })
                    })
                    .collect();
            }
        };
        let packets: Vec<Tracking> = json::find_array(&v, &["packet_list"])
            .iter()
            .filter_map(Value::as_object)
            .filter_map(parse_packet)
            .collect();
        tracking_numbers
            .iter()
            .map(|tn| {
                packets
                    .iter()
                    .find(|p| p.tracking_number == *tn)
                    .cloned()
                    .ok_or_else(|| Error::NotFound {
                        courier: KIND,
                        message: tn.clone(),
                    })
            })
            .collect()
    }

    async fn cancel(&self, tracking_number: &str) -> Result<()> {
        self.post(
            "cancelBookedPackets",
            json!({ "cn_numbers": tracking_number }),
            Idempotent::No,
        )
        .await
        .map(|_| ())
    }

    async fn cities(&self) -> Result<Vec<City>> {
        let v = self
            .post("getAllCities", json!({}), Idempotent::Yes)
            .await?;
        Ok(json::find_array(&v, &["city_list", "cities", "data"])
            .iter()
            .filter_map(Value::as_object)
            .filter_map(|o| {
                Some(City {
                    id: json::get_str(o, &["id", "city_id"])?,
                    name: json::get_str(o, &["name", "city_name"]).unwrap_or_default(),
                })
            })
            .collect())
    }

    async fn rate(&self, q: &RateQuery) -> Result<Rate> {
        let body = json!({
            "packet_weight": q.weight_grams,
            "shipment_type": "overnight",
            "origin_city": q.origin_city,
            "destination_city": q.destination_city,
            "cod_amount": q.cod_amount.rupees(),
        });
        let v = self.post("getTariffDetails", body, Idempotent::Yes).await?;
        let charge = json::find_scalar(
            &v,
            &[
                "total_charges",
                "shipment_charges",
                "packet_charges",
                "charges",
            ],
        )
        .and_then(Paisa::from_json)
        .ok_or_else(|| Error::Decode(format!("no charge in Leopards tariff reply: {v}")))?;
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
        let v = self
            .post(
                "getPaymentDetails",
                json!({ "cn_numbers": tns.join(",") }),
                Idempotent::Yes,
            )
            .await?;
        Ok(json::find_array(&v, &["payment_list", "data"])
            .iter()
            .filter_map(Value::as_object)
            .filter_map(|o| {
                Some(CodRecord {
                    courier: KIND,
                    tracking_number: json::get_str(
                        o,
                        &["booked_packet_cn", "track_number", "cn_number"],
                    )?,
                    order_ref: json::get_str(o, &["booked_packet_order_id", "order_id"]),
                    cod_amount: json::get(
                        o,
                        &[
                            "booked_packet_collect_amount",
                            "collect_amount",
                            "cod_amount",
                        ],
                    )
                    .and_then(Paisa::from_json),
                    charges: json::get(o, &["shipment_charges", "charges"])
                        .and_then(Paisa::from_json),
                    paid: json::get_str(o, &["payment_status", "status"]).map(|s| {
                        s.to_ascii_lowercase().contains("paid")
                            && !s.to_ascii_lowercase().contains("unpaid")
                    }),
                    paid_on: json::get_str(o, &["payment_date", "paid_date"]),
                    status: json::get_str(o, &["booked_packet_status"])
                        .map(|s| ShipmentStatus::from_courier(KIND, &s)),
                    raw: Value::Object(o.clone()),
                })
            })
            .collect())
    }
}
