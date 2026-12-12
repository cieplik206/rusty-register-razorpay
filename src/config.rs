//! The `RAZORPAY_*` settings, and what the admin panel saved for the method
//! (`sales.payment_methods.razorpay.*` rows of `core_config`, the codes the built-in method used,
//! edited through the plugin's section of the panel, see [`crate::admin`]).
//!
//! The method stays out of checkout until `RAZORPAY_ENABLED` is on and a key pair of the active
//! mode is known. The panel's status switch can take it out of a channel's checkout again, but
//! never turns it on by itself. A value set in the environment wins; a value left unset falls back
//! to the row the shop saved in the panel, so an upgraded shop keeps its keys, titles and merchant
//! details. The defaults the core shipped in its configuration files (placeholder keys among them)
//! are never read.

use laravel::config::Section;
use laravel::time::ExactDuration;
use rusty_register::models::core::CoreConfig;

use crate::lang;

/// Razorpay's API.
pub const API_URL: &str = "https://api.razorpay.com/v1";

/// The code prefix of the settings the built-in method saved.
const LEGACY_PREFIX: &str = "sales.payment_methods.razorpay.";

/// The environment's settings.
#[derive(Clone, Section)]
pub struct RazorpayConfig {
    /// Offer Razorpay at checkout at all.
    #[env("RAZORPAY_ENABLED", default = false)]
    pub enabled: bool,
    /// Test mode (`rzp_test_` keys) rather than live mode; the panel's `sandbox`, else on.
    #[env("RAZORPAY_SANDBOX")]
    pub sandbox: Option<bool>,
    /// The key pair checkout and the API use; the panel's pair of the mode when unset.
    #[env("RAZORPAY_KEY_ID")]
    pub key_id: Option<String>,
    #[env("RAZORPAY_KEY_SECRET")]
    pub key_secret: Option<String>,
    /// The secret of the webhook set up in Razorpay's dashboard; without it the webhook
    /// endpoint answers 404.
    #[env("RAZORPAY_WEBHOOK_SECRET")]
    pub webhook_secret: Option<String>,
    /// How checkout lists the method; the panel's values, else the plugin's translations.
    #[env("RAZORPAY_TITLE")]
    pub title: Option<String>,
    #[env("RAZORPAY_DESCRIPTION")]
    pub description: Option<String>,
    #[env("RAZORPAY_SORT")]
    pub sort: Option<i64>,
    /// The name and description Razorpay's checkout window shows.
    #[env("RAZORPAY_MERCHANT_NAME")]
    pub merchant_name: Option<String>,
    #[env("RAZORPAY_MERCHANT_DESCRIPTION")]
    pub merchant_description: Option<String>,
    /// The accent colour of Razorpay's checkout window.
    #[env("RAZORPAY_THEME_COLOR", default = "#0041FF")]
    pub theme_color: String,
    /// The API base URL, when it is not Razorpay's (a local test double).
    #[env("RAZORPAY_API_URL")]
    pub api_url: Option<String>,
    /// How long a request to Razorpay may take.
    #[env("RAZORPAY_TIMEOUT", seconds, default = 15)]
    pub timeout: ExactDuration,
    /// Read the panel's settings (the built-in method's codes) for what the environment leaves
    /// unset, and the panel's status switch.
    #[env("RAZORPAY_LEGACY_SETTINGS", default = true)]
    pub legacy_settings: bool,
}

impl std::fmt::Debug for RazorpayConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RazorpayConfig")
            .field("enabled", &self.enabled)
            .field("sandbox", &self.sandbox)
            .field("key_id", &self.key_id)
            .field("api_url", &self.api_url)
            .finish_non_exhaustive()
    }
}

impl RazorpayConfig {
    /// The current application's settings.
    pub fn current() -> Self {
        laravel::config().section::<Self>().clone()
    }

    pub fn api_base(&self) -> String {
        match filled(&self.api_url) {
            Some(url) => url.trim_end_matches('/').to_owned(),
            None => API_URL.to_owned(),
        }
    }

    pub fn webhook_secret(&self) -> Option<String> {
        filled(&self.webhook_secret)
    }
}

/// A key id and the secret that goes with it: the Razorpay account the plugin acts for.
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    pub key_id: String,
    pub key_secret: String,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Credentials")
            .field("key_id", &self.key_id)
            .finish_non_exhaustive()
    }
}

/// The settings in force for the current channel and locale: the environment over the panel.
#[derive(Clone, Debug)]
pub struct Settings {
    pub enabled: bool,
    pub sandbox: bool,
    /// The key pair of the mode, when both halves are known and fit the mode.
    pub credentials: Option<Credentials>,
    /// The title and description checkout lists, when the shop set them; see [`Settings::title`].
    pub title_override: Option<String>,
    pub description_override: Option<String>,
    pub sort: i64,
    pub merchant_name: Option<String>,
    pub merchant_description: Option<String>,
    /// A logo the shop uploaded through the panel, as a storage path.
    pub image_path: Option<String>,
    pub theme_color: String,
}

impl Settings {
    /// The settings for the current request's channel and locale.
    pub async fn load() -> laravel::Result<Self> {
        let config = RazorpayConfig::current();
        let legacy = if config.legacy_settings {
            Legacy::load().await?
        } else {
            Legacy::default()
        };

        Ok(Self::resolve(&config, &legacy))
    }

    /// The environment over the panel's rows.
    pub fn resolve(config: &RazorpayConfig, legacy: &Legacy) -> Self {
        let sandbox = config
            .sandbox
            .or_else(|| legacy.get("sandbox").map(|value| truthy(&value)))
            .unwrap_or(true);

        let (key_id, key_secret) = match (filled(&config.key_id), filled(&config.key_secret)) {
            (Some(key_id), Some(key_secret)) => (Some(key_id), Some(key_secret)),
            (None, None) if sandbox => (legacy.get("test_client_id"), legacy.get("test_client_secret")),
            (None, None) => (legacy.get("client_id"), legacy.get("client_secret")),
            // Half a pair in the environment is a mistake, not a reason to mix in the panel's.
            _ => (None, None),
        };

        let credentials = match (key_id, key_secret) {
            (Some(key_id), Some(key_secret)) if key_fits_mode(&key_id, sandbox) => {
                Some(Credentials { key_id, key_secret })
            }
            (Some(key_id), Some(_)) => {
                tracing::warn!(
                    key_id = %key_id,
                    sandbox,
                    "razorpay: the key does not belong to the configured mode; the method stays off"
                );
                None
            }
            _ => None,
        };

        // The panel's switch, when the shop saved it for the channel; nothing saved leaves the
        // environment's word.
        let switched_on = legacy.get("active").is_none_or(|value| truthy(&value));

        Self {
            enabled: config.enabled && switched_on,
            sandbox,
            credentials,
            title_override: filled(&config.title).or_else(|| legacy.get("title")),
            description_override: filled(&config.description).or_else(|| legacy.get("description")),
            sort: config
                .sort
                .or_else(|| legacy.get("sort").and_then(|sort| sort.trim().parse().ok()))
                .unwrap_or(2),
            merchant_name: filled(&config.merchant_name).or_else(|| legacy.get("merchant_name")),
            merchant_description: filled(&config.merchant_description).or_else(|| legacy.get("merchant_desc")),
            image_path: legacy.get("image"),
            theme_color: config.theme_color.clone(),
        }
    }

    /// The title checkout lists: the shop's, else the plugin's translation.
    pub fn title(&self) -> String {
        self.title_override.clone().unwrap_or_else(|| lang::get("app.title"))
    }

    /// The description checkout lists: the shop's, else the plugin's translation.
    pub fn description(&self) -> String {
        self.description_override
            .clone()
            .unwrap_or_else(|| lang::get("app.description"))
    }

    /// Whether checkout may offer the method at all: switched on, with a key pair of the mode.
    pub fn is_offered(&self) -> bool {
        self.enabled && self.credentials.is_some()
    }
}

/// A test key never runs in live mode, nor a live key in test mode.
pub fn key_fits_mode(key_id: &str, sandbox: bool) -> bool {
    if sandbox {
        !key_id.starts_with("rzp_live_")
    } else {
        !key_id.starts_with("rzp_test_")
    }
}

/// The settings the shop saved through the admin panel (under the built-in method's codes), for
/// one channel and locale.
#[derive(Clone, Debug, Default)]
pub struct Legacy {
    values: Vec<(String, String)>,
}

impl Legacy {
    /// The rows of the request's channel and locale, falling back to rows saved for every channel
    /// or locale.
    pub async fn load() -> laravel::Result<Self> {
        let core = rusty_register::support::core::load().await?;
        let channel = core.requested_channel_code();
        let locale = core.requested_locale_code();

        let rows = CoreConfig::query()
            .filter(CoreConfig::code.starts_with(LEGACY_PREFIX))
            .get()
            .await?;

        let mut values: Vec<(String, String, u8)> = Vec::new();

        for row in rows {
            let Some(field) = row.code.strip_prefix(LEGACY_PREFIX) else {
                continue;
            };

            let channel_rank = match (&row.channel_code, &channel) {
                (Some(saved), Some(current)) if saved == current => 2,
                (None, _) => 1,
                _ => continue,
            };
            let locale_rank = match &row.locale_code {
                Some(saved) if *saved == locale => 2,
                None => 1,
                _ => continue,
            };
            let rank = channel_rank * 3 + locale_rank;

            match values.iter_mut().find(|(name, _, _)| name == field) {
                Some(existing) if existing.2 >= rank => {}
                Some(existing) => *existing = (field.to_owned(), row.value, rank),
                None => values.push((field.to_owned(), row.value, rank)),
            }
        }

        Ok(Self {
            values: values.into_iter().map(|(name, value, _)| (name, value)).collect(),
        })
    }

    /// Settings given directly, as tests and tools build them.
    pub fn from_values(values: &[(&str, &str)]) -> Self {
        Self {
            values: values
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
        }
    }

    /// The saved value of a field, when it is not blank.
    pub fn get(&self, field: &str) -> Option<String> {
        self.values
            .iter()
            .find(|(name, _)| name == field)
            .map(|(_, value)| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    }
}

fn filled(value: &Option<String>) -> Option<String> {
    value
        .as_ref()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

/// PHP's truthiness of a saved switch.
fn truthy(value: &str) -> bool {
    !matches!(value.trim(), "" | "0" | "false")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> RazorpayConfig {
        RazorpayConfig {
            enabled: true,
            sandbox: None,
            key_id: None,
            key_secret: None,
            webhook_secret: None,
            title: None,
            description: None,
            sort: None,
            merchant_name: None,
            merchant_description: None,
            theme_color: "#0041FF".into(),
            api_url: None,
            timeout: std::time::Duration::from_secs(15).into(),
            legacy_settings: true,
        }
    }

    #[test]
    fn uses_the_panels_test_keys_in_test_mode_and_its_live_keys_in_live_mode() {
        let legacy = Legacy::from_values(&[
            ("sandbox", "1"),
            ("test_client_id", "rzp_test_PanelKey"),
            ("test_client_secret", "panel-test-secret"),
            ("client_id", "rzp_live_PanelKey"),
            ("client_secret", "panel-live-secret"),
        ]);

        let settings = Settings::resolve(&config(), &legacy);
        assert!(settings.sandbox);
        assert_eq!(settings.credentials.unwrap().key_id, "rzp_test_PanelKey");

        let live = Legacy::from_values(&[
            ("sandbox", "0"),
            ("client_id", "rzp_live_PanelKey"),
            ("client_secret", "panel-live-secret"),
        ]);
        let settings = Settings::resolve(&config(), &live);
        assert!(!settings.sandbox);
        assert_eq!(settings.credentials.unwrap().key_secret, "panel-live-secret");
    }

    #[test]
    fn the_environment_wins_over_the_panel() {
        let mut config = config();
        config.key_id = Some("rzp_test_EnvKey".into());
        config.key_secret = Some("env-secret".into());
        config.title = Some("Pay with Razorpay".into());
        config.sort = Some(7);

        let legacy = Legacy::from_values(&[
            ("test_client_id", "rzp_test_PanelKey"),
            ("test_client_secret", "panel-secret"),
            ("title", "Panel title"),
            ("sort", "3"),
            ("merchant_name", "Panel merchant"),
        ]);

        let settings = Settings::resolve(&config, &legacy);
        assert_eq!(settings.credentials.unwrap().key_id, "rzp_test_EnvKey");
        assert_eq!(settings.title_override.as_deref(), Some("Pay with Razorpay"));
        assert_eq!(settings.sort, 7);
        assert_eq!(settings.merchant_name.as_deref(), Some("Panel merchant"));
    }

    #[test]
    fn half_a_key_pair_or_a_key_of_the_other_mode_keeps_the_method_off() {
        let mut half = config();
        half.key_id = Some("rzp_test_EnvKey".into());
        let legacy = Legacy::from_values(&[
            ("test_client_id", "rzp_test_PanelKey"),
            ("test_client_secret", "panel-secret"),
        ]);
        assert!(!Settings::resolve(&half, &legacy).is_offered());

        let mut live_key_in_test_mode = config();
        live_key_in_test_mode.key_id = Some("rzp_live_EnvKey".into());
        live_key_in_test_mode.key_secret = Some("env-secret".into());
        assert!(!Settings::resolve(&live_key_in_test_mode, &Legacy::default()).is_offered());

        let mut test_key_in_live_mode = config();
        test_key_in_live_mode.sandbox = Some(false);
        test_key_in_live_mode.key_id = Some("rzp_test_EnvKey".into());
        test_key_in_live_mode.key_secret = Some("env-secret".into());
        assert!(!Settings::resolve(&test_key_in_live_mode, &Legacy::default()).is_offered());
    }

    #[test]
    fn stays_off_until_enabled_and_without_keys() {
        let mut config = config();
        config.key_id = Some("rzp_test_EnvKey".into());
        config.key_secret = Some("env-secret".into());
        assert!(Settings::resolve(&config, &Legacy::default()).is_offered());

        config.enabled = false;
        assert!(!Settings::resolve(&config, &Legacy::default()).is_offered());

        let mut keyless = self::config();
        keyless.enabled = true;
        assert!(!Settings::resolve(&keyless, &Legacy::default()).is_offered());
    }

    #[test]
    fn the_panels_status_switch_takes_the_method_out_but_never_turns_it_on() {
        let panel = |active: &str| {
            Legacy::from_values(&[
                ("active", active),
                ("test_client_id", "rzp_test_PanelKey"),
                ("test_client_secret", "panel-test-secret"),
            ])
        };

        assert!(Settings::resolve(&config(), &panel("1")).is_offered());
        assert!(!Settings::resolve(&config(), &panel("0")).is_offered());
        assert!(
            Settings::resolve(&config(), &panel("")).is_offered(),
            "a blank switch was never saved"
        );

        let mut disabled = config();
        disabled.enabled = false;
        assert!(!Settings::resolve(&disabled, &panel("1")).is_offered());
    }

    #[test]
    fn never_prints_the_secrets() {
        let credentials = Credentials {
            key_id: "rzp_test_EnvKey".into(),
            key_secret: "do-not-print".into(),
        };
        let mut config = config();
        config.key_secret = Some("do-not-print".into());
        config.webhook_secret = Some("do-not-print".into());

        assert!(!format!("{credentials:?}").contains("do-not-print"));
        assert!(!format!("{config:?}").contains("do-not-print"));
    }
}
