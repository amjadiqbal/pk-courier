//! Laravel Rust integration (`laravel` feature).
//!
//! Register the provider in `src/app.rs`:
//!
//! ```ignore
//! Application::configure()
//!     .with_providers(|providers| {
//!         providers.add(pk_courier::laravel::PkCourierServiceProvider::new());
//!     })
//! ```
//!
//! Set the variables for the couriers you use in `.env` (unset couriers are
//! simply not available):
//!
//! ```ini
//! PK_COURIER_ENV=sandbox                  # or production
//! PK_COURIER_SHIPPER_NAME="My Shop"
//! PK_COURIER_SHIPPER_PHONE=03001234567
//! PK_COURIER_SHIPPER_ADDRESS="Shop 4, Main Boulevard"
//! PK_COURIER_SHIPPER_CITY=Lahore
//! TCS_CLIENT_ID=...       TCS_CLIENT_SECRET=...
//! TCS_USERNAME=...        TCS_PASSWORD=...
//! TCS_ACCOUNT_NO=...      TCS_COST_CENTER=...
//! LEOPARDS_API_KEY=...    LEOPARDS_API_PASSWORD=...   LEOPARDS_ORIGIN_CITY=self
//! POSTEX_TOKEN=...        POSTEX_PICKUP_ADDRESS_CODE=...
//! TRAX_API_KEY=...        TRAX_PICKUP_ADDRESS_ID=...
//! PK_COURIER_FAKE=false   # true adds the in-memory FakeCourier (tests, demos)
//! ```
//!
//! Inject [`Couriers`] in handlers and pick one:
//!
//! ```ignore
//! use laravel::container::Inject;
//! use pk_courier::{Courier, CourierKind, laravel::Couriers};
//!
//! async fn track(couriers: Inject<Couriers>, tn: String) -> laravel::Result<String> {
//!     let t = couriers.get(CourierKind::Tcs)?.track(&tn).await?;
//!     Ok(t.status.to_string())
//! }
//! ```
//!
//! **Tracking poller.** Couriers here have no webhooks, so give the provider a
//! [`TrackingSource`] (your open shipments) and it schedules a poll every
//! `PK_COURIER_POLL_MINUTES` (default 30). Each status change dispatches
//! [`ShipmentStatusChanged`]; run `schedule:run` every minute as usual.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use laravel::config::{Config, Env, Section};
use laravel::container::{Container, Inject, Registrar};
use laravel::foundation::ServiceProvider;

use crate::any::AnyCourier;
use crate::courier::Courier;
use crate::error::Error;
use crate::fake::FakeCourier;
use crate::model::{Contact, CourierKind, Environment, Tracking};
use crate::status::ShipmentStatus;
use crate::{leopards, postex, tcs, trax};

/// Settings read from the environment.
#[derive(Clone, Section)]
pub struct PkCourierConfig {
    /// `sandbox` or `production`.
    #[env("PK_COURIER_ENV", default = "sandbox")]
    pub environment: String,
    /// Minutes between tracking polls (1-59; 60 or more polls hourly).
    #[env("PK_COURIER_POLL_MINUTES", default = 30)]
    pub poll_minutes: u32,
    /// Add [`FakeCourier`].
    #[env("PK_COURIER_FAKE", default = false)]
    pub fake: bool,

    /// Shipper name.
    #[env("PK_COURIER_SHIPPER_NAME")]
    pub shipper_name: Option<String>,
    /// Shipper phone.
    #[env("PK_COURIER_SHIPPER_PHONE")]
    pub shipper_phone: Option<String>,
    /// Shipper address.
    #[env("PK_COURIER_SHIPPER_ADDRESS")]
    pub shipper_address: Option<String>,
    /// Shipper city name.
    #[env("PK_COURIER_SHIPPER_CITY")]
    pub shipper_city: Option<String>,

    /// TCS `clientid`.
    #[env("TCS_CLIENT_ID")]
    pub tcs_client_id: Option<String>,
    /// TCS `clientsecret`.
    #[env("TCS_CLIENT_SECRET")]
    pub tcs_client_secret: Option<String>,
    /// TCS ECOM username.
    #[env("TCS_USERNAME")]
    pub tcs_username: Option<String>,
    /// TCS ECOM password.
    #[env("TCS_PASSWORD")]
    pub tcs_password: Option<String>,
    /// TCS account number.
    #[env("TCS_ACCOUNT_NO")]
    pub tcs_account_no: Option<String>,
    /// TCS cost centre code.
    #[env("TCS_COST_CENTER")]
    pub tcs_cost_center: Option<String>,
    /// TCS host override.
    #[env("TCS_BASE_URL")]
    pub tcs_base_url: Option<String>,

    /// Leopards `api_key`.
    #[env("LEOPARDS_API_KEY")]
    pub leopards_api_key: Option<String>,
    /// Leopards `api_password`.
    #[env("LEOPARDS_API_PASSWORD")]
    pub leopards_api_password: Option<String>,
    /// Leopards origin city id.
    #[env("LEOPARDS_ORIGIN_CITY")]
    pub leopards_origin_city: Option<String>,
    /// Leopards base override.
    #[env("LEOPARDS_BASE_URL")]
    pub leopards_base_url: Option<String>,

    /// PostEx token.
    #[env("POSTEX_TOKEN")]
    pub postex_token: Option<String>,
    /// PostEx pickup address code.
    #[env("POSTEX_PICKUP_ADDRESS_CODE")]
    pub postex_pickup_address_code: Option<String>,
    /// PostEx base override.
    #[env("POSTEX_BASE_URL")]
    pub postex_base_url: Option<String>,

    /// Trax API key.
    #[env("TRAX_API_KEY")]
    pub trax_api_key: Option<String>,
    /// Trax pickup address id.
    #[env("TRAX_PICKUP_ADDRESS_ID")]
    pub trax_pickup_address_id: Option<u64>,
    /// Trax host override.
    #[env("TRAX_BASE_URL")]
    pub trax_base_url: Option<String>,
}

impl fmt::Debug for PkCourierConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PkCourierConfig")
            .field("environment", &self.environment)
            .field("poll_minutes", &self.poll_minutes)
            .field("fake", &self.fake)
            .finish_non_exhaustive()
    }
}

fn set(v: &Option<String>) -> Option<String> {
    v.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

impl PkCourierConfig {
    /// The environment.
    pub fn environment(&self) -> crate::Result<Environment> {
        Environment::parse(&self.environment)
    }

    fn shipper(&self) -> Contact {
        Contact::new(
            set(&self.shipper_name).unwrap_or_default(),
            set(&self.shipper_phone).unwrap_or_default(),
            set(&self.shipper_address).unwrap_or_default(),
            set(&self.shipper_city).unwrap_or_default(),
        )
    }

    /// Build every courier whose settings are present. A courier with only
    /// some of its settings is an error, so typos don't silently disable it.
    pub fn build(&self) -> crate::Result<Couriers> {
        let env = self.environment()?;
        let mut list: Vec<AnyCourier> = Vec::new();

        let tcs_vars = [
            ("TCS_CLIENT_ID", &self.tcs_client_id),
            ("TCS_CLIENT_SECRET", &self.tcs_client_secret),
            ("TCS_USERNAME", &self.tcs_username),
            ("TCS_PASSWORD", &self.tcs_password),
            ("TCS_ACCOUNT_NO", &self.tcs_account_no),
            ("TCS_COST_CENTER", &self.tcs_cost_center),
        ];
        if let Some(v) = all_or_none(&tcs_vars)? {
            let mut c = tcs::Config::new(
                env,
                &v[0],
                &v[1],
                &v[2],
                &v[3],
                &v[4],
                &v[5],
                self.shipper(),
            );
            c.base_url = set(&self.tcs_base_url);
            list.push(AnyCourier::Tcs(tcs::Client::new(c)?));
        }

        let leo_vars = [
            ("LEOPARDS_API_KEY", &self.leopards_api_key),
            ("LEOPARDS_API_PASSWORD", &self.leopards_api_password),
        ];
        if let Some(v) = all_or_none(&leo_vars)? {
            let mut c = leopards::Config::new(env, &v[0], &v[1], self.shipper());
            if let Some(o) = set(&self.leopards_origin_city) {
                c.origin_city = o;
            }
            c.base_url = set(&self.leopards_base_url);
            list.push(AnyCourier::Leopards(leopards::Client::new(c)?));
        }

        if let Some(token) = set(&self.postex_token) {
            let mut c = postex::Config::new(env, token);
            c.pickup_address_code = set(&self.postex_pickup_address_code);
            c.base_url = set(&self.postex_base_url);
            list.push(AnyCourier::PostEx(postex::Client::new(c)?));
        }

        match (set(&self.trax_api_key), self.trax_pickup_address_id) {
            (Some(key), Some(id)) => {
                let mut c = trax::Config::new(env, key, id);
                c.base_url = set(&self.trax_base_url);
                list.push(AnyCourier::Trax(trax::Client::new(c)?));
            }
            (None, None) => {}
            _ => {
                return Err(Error::Config(
                    "set both TRAX_API_KEY and TRAX_PICKUP_ADDRESS_ID".into(),
                ));
            }
        }

        if self.fake {
            list.push(AnyCourier::Fake(FakeCourier::new()));
        }
        Ok(Couriers {
            list: list.into_iter().map(Arc::new).collect(),
        })
    }
}

fn all_or_none(vars: &[(&str, &Option<String>)]) -> crate::Result<Option<Vec<String>>> {
    let values: Vec<Option<String>> = vars.iter().map(|(_, v)| set(v)).collect();
    if values.iter().all(Option::is_none) {
        return Ok(None);
    }
    let missing: Vec<&str> = vars
        .iter()
        .zip(&values)
        .filter(|(_, v)| v.is_none())
        .map(|((n, _), _)| *n)
        .collect();
    if !missing.is_empty() {
        return Err(Error::Config(format!("missing {}", missing.join(", "))));
    }
    Ok(Some(values.into_iter().flatten().collect()))
}

/// The configured couriers. Registered as a singleton.
#[derive(Debug, Clone)]
pub struct Couriers {
    list: Vec<Arc<AnyCourier>>,
}

impl Couriers {
    /// The client for `kind`, or [`Error::Config`] when it isn't configured.
    pub fn get(&self, kind: CourierKind) -> crate::Result<Arc<AnyCourier>> {
        self.list
            .iter()
            .find(|c| c.kind() == kind)
            .cloned()
            .ok_or_else(|| Error::Config(format!("{kind} is not configured")))
    }

    /// Which couriers are configured.
    #[must_use]
    pub fn kinds(&self) -> Vec<CourierKind> {
        self.list.iter().map(|c| c.kind()).collect()
    }

    /// The fake, when `PK_COURIER_FAKE=true`.
    #[must_use]
    pub fn fake(&self) -> Option<FakeCourier> {
        self.list.iter().find_map(|c| match c.as_ref() {
            AnyCourier::Fake(f) => Some(f.clone()),
            _ => None,
        })
    }
}

/// Dispatched when a polled shipment's normalised status changes.
///
/// ```ignore
/// async fn notify(e: laravel::event::Event<ShipmentStatusChanged>) -> laravel::Result<()> {
///     if e.to.is_delivered() { /* mark order paid on delivery */ }
///     Ok(())
/// }
/// ```
#[derive(Debug, Clone, laravel::event::Event)]
pub struct ShipmentStatusChanged {
    /// Courier.
    pub courier: CourierKind,
    /// Consignment number.
    pub tracking_number: String,
    /// The previous status, `None` the first time it is seen.
    pub from: Option<ShipmentStatus>,
    /// The new status.
    pub to: ShipmentStatus,
    /// The full tracking reply.
    pub tracking: Tracking,
}

/// What one poll did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PollReport {
    /// Shipments checked.
    pub checked: usize,
    /// Status changes dispatched.
    pub changed: usize,
    /// Tracking errors: (courier, tracking number, message).
    pub errors: Vec<(CourierKind, String, String)>,
}

/// The future [`TrackingSource::active`] returns.
pub type ActiveShipments<'a> =
    Pin<Box<dyn Future<Output = laravel::Result<Vec<(CourierKind, String)>>> + Send + 'a>>;

/// Your open shipments, for the scheduled poller.
pub trait TrackingSource: Send + Sync + 'static {
    /// Shipments to poll (usually: booked, not final).
    fn active(&self) -> ActiveShipments<'_>;
}

const STATUS_TTL: Duration = Duration::from_secs(120 * 24 * 3600);

fn key(kind: CourierKind, tn: &str) -> String {
    format!("pk-courier:status:{}:{tn}", kind.as_str())
}

/// Track `shipments`, remember each status in the default cache and
/// dispatch [`ShipmentStatusChanged`] for every change. Tracking errors are
/// reported, not raised, so one bad number doesn't stop the rest.
pub async fn poll(
    couriers: &Couriers,
    shipments: &[(CourierKind, String)],
) -> laravel::Result<PollReport> {
    let mut report = PollReport::default();
    for (kind, tn) in shipments {
        report.checked += 1;
        let tracking = match couriers.get(*kind) {
            Ok(c) => c.track(tn).await,
            Err(e) => Err(e),
        };
        let tracking = match tracking {
            Ok(t) => t,
            Err(e) => {
                report.errors.push((*kind, tn.clone(), e.to_string()));
                continue;
            }
        };
        let k = key(*kind, tn);
        let previous: Option<ShipmentStatus> = laravel::cache::get(&k).await?;
        if previous == Some(tracking.status) {
            continue;
        }
        laravel::cache::put(&k, tracking.status, STATUS_TTL).await?;
        report.changed += 1;
        ShipmentStatusChanged {
            courier: *kind,
            tracking_number: tn.clone(),
            from: previous,
            to: tracking.status,
            tracking,
        }
        .dispatch()
        .await?;
    }
    Ok(report)
}

/// Registers [`Couriers`] and, with [`poll_with`](Self::poll_with), the
/// scheduled tracking poller (`pk-courier:poll`).
#[derive(Clone, Default)]
pub struct PkCourierServiceProvider {
    source: Option<Arc<dyn TrackingSource>>,
}

impl fmt::Debug for PkCourierServiceProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PkCourierServiceProvider")
            .field("poller", &self.source.is_some())
            .finish()
    }
}

impl PkCourierServiceProvider {
    /// Without a poller.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Schedule the tracking poller over `source`.
    #[must_use]
    pub fn poll_with(mut self, source: impl TrackingSource) -> Self {
        self.source = Some(Arc::new(source));
        self
    }
}

impl ServiceProvider for PkCourierServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.singleton(async |app| Ok(app.config().section::<PkCourierConfig>().build()?));
        if let Some(source) = self.source.clone() {
            let minutes = app
                .config()
                .section::<PkCourierConfig>()
                .poll_minutes
                .max(1);
            let cron = if minutes >= 60 {
                "0 * * * *".to_owned()
            } else {
                format!("*/{minutes} * * * *")
            };
            app.schedule()
                .call(move |couriers: Inject<Couriers>| {
                    let source = source.clone();
                    async move {
                        let shipments = source.active().await?;
                        poll(&couriers, &shipments).await?;
                        laravel::Result::Ok(())
                    }
                })
                .name("pk-courier:poll")
                .cron(cron)
                .without_overlapping();
        }
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        app.config().section::<PkCourierConfig>().build()?;
        Ok(())
    }
}
