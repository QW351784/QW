//! Weather for the dock's left island: the current temperature and a WMO weather code from
//! Open-Meteo (no key). Parsing, the weather-code mapping, condition words and request URLs are
//! pure and tested with canned answers.
//!
//! Ported from RustyFiles `rf-win/src/weather.rs` and `rf-app/src/dock/weather_text.rs` (MIT).
//! WinHTTP requests, refresh timers and GPUI drawing stay in the app. Condition words are given
//! in English and Chinese, matching QW's other bilingual core text.

#![forbid(unsafe_code)]

use serde::Deserialize;

/// How often the app should ask again.
pub const REFRESH_EVERY_SECS: u64 = 30 * 60;
/// One request's limit for connecting, sending and receiving, each.
pub const TIMEOUT_MS: u32 = 8_000;
/// An answer bigger than this is not an Open-Meteo answer.
pub const MAX_BODY: usize = 256 * 1024;

const GEOCODING: &str = "https://geocoding-api.open-meteo.com/v1/search";
const FORECAST: &str = "https://api.open-meteo.com/v1/forecast";

/// The condition families the WMO codes fall into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Condition {
    /// Clear sky.
    Clear,
    /// Mainly clear.
    MainlyClear,
    /// Partly cloudy.
    PartlyCloudy,
    /// Overcast.
    Overcast,
    /// Fog.
    Fog,
    /// Drizzle.
    Drizzle,
    /// Rain.
    Rain,
    /// Freezing rain.
    FreezingRain,
    /// Rain showers.
    RainShowers,
    /// Snow.
    Snow,
    /// Snow grains.
    SnowGrains,
    /// Snow showers.
    SnowShowers,
    /// Thunderstorm.
    Thunderstorm,
    /// Thunderstorm with hail.
    ThunderstormHail,
    /// A code outside every documented group.
    Unknown,
}

/// Every documented condition group, in label order. [`Condition::Unknown`] is not part of it.
pub const GROUPS: [Condition; 14] = [
    Condition::Clear,
    Condition::MainlyClear,
    Condition::PartlyCloudy,
    Condition::Overcast,
    Condition::Fog,
    Condition::Drizzle,
    Condition::Rain,
    Condition::FreezingRain,
    Condition::RainShowers,
    Condition::Snow,
    Condition::SnowGrains,
    Condition::SnowShowers,
    Condition::Thunderstorm,
    Condition::ThunderstormHail,
];

/// WMO weather interpretation codes, as Open-Meteo documents them.
#[must_use]
pub fn condition(code: u8) -> Condition {
    match code {
        0 => Condition::Clear,
        1 => Condition::MainlyClear,
        2 => Condition::PartlyCloudy,
        3 => Condition::Overcast,
        45 | 48 => Condition::Fog,
        51 | 53 | 55 => Condition::Drizzle,
        56 | 57 | 66 | 67 => Condition::FreezingRain,
        61 | 63 | 65 => Condition::Rain,
        71 | 73 | 75 => Condition::Snow,
        77 => Condition::SnowGrains,
        80..=82 => Condition::RainShowers,
        85 | 86 => Condition::SnowShowers,
        95 => Condition::Thunderstorm,
        96 | 99 => Condition::ThunderstormHail,
        _ => Condition::Unknown,
    }
}

/// The Segoe Fluent Icons code point for a condition. The font has no weather set of its own, so
/// conditions share: sun by day and moon by night for clear skies, the cloud for partly cloudy,
/// overcast and unknown, the lines for fog, the drop for every kind of rain, the asterisk for
/// every kind of snow, the bolt for thunder.
#[must_use]
pub fn glyph(code: u8, is_day: bool) -> char {
    match condition(code) {
        Condition::Clear | Condition::MainlyClear => {
            if is_day {
                '\u{E706}'
            } else {
                '\u{EC46}'
            }
        }
        Condition::PartlyCloudy | Condition::Overcast | Condition::Unknown => '\u{E753}',
        Condition::Fog => '\u{EA37}',
        Condition::Drizzle | Condition::Rain | Condition::FreezingRain | Condition::RainShowers => {
            '\u{EB42}'
        }
        Condition::Snow | Condition::SnowGrains | Condition::SnowShowers => '\u{EA38}',
        Condition::Thunderstorm | Condition::ThunderstormHail => '\u{E945}',
    }
}

/// The English words for a condition group; `None` for a code that belongs to none.
#[must_use]
pub fn condition_en(c: Condition) -> Option<&'static str> {
    Some(match c {
        Condition::Clear => "Clear",
        Condition::MainlyClear => "Mainly clear",
        Condition::PartlyCloudy => "Partly cloudy",
        Condition::Overcast => "Overcast",
        Condition::Fog => "Fog",
        Condition::Drizzle => "Drizzle",
        Condition::Rain => "Rain",
        Condition::FreezingRain => "Freezing rain",
        Condition::RainShowers => "Rain showers",
        Condition::Snow => "Snow",
        Condition::SnowGrains => "Snow grains",
        Condition::SnowShowers => "Snow showers",
        Condition::Thunderstorm => "Thunderstorm",
        Condition::ThunderstormHail => "Thunderstorm with hail",
        Condition::Unknown => return None,
    })
}

/// The Chinese words for a condition group; `None` for a code that belongs to none.
#[must_use]
pub fn condition_zh(c: Condition) -> Option<&'static str> {
    Some(match c {
        Condition::Clear => "晴",
        Condition::MainlyClear => "大部晴朗",
        Condition::PartlyCloudy => "多云",
        Condition::Overcast => "阴",
        Condition::Fog => "雾",
        Condition::Drizzle => "毛毛雨",
        Condition::Rain => "雨",
        Condition::FreezingRain => "冻雨",
        Condition::RainShowers => "阵雨",
        Condition::Snow => "雪",
        Condition::SnowGrains => "米雪",
        Condition::SnowShowers => "阵雪",
        Condition::Thunderstorm => "雷暴",
        Condition::ThunderstormHail => "雷暴伴冰雹",
        Condition::Unknown => return None,
    })
}

/// The English and Chinese words for a WMO weather code; `None` for a code outside every group.
#[must_use]
pub fn code_label(code: u8) -> Option<(&'static str, &'static str)> {
    let c = condition(code);
    Some((condition_en(c)?, condition_zh(c)?))
}

/// "12°", "-3°", "0°" (a temperature that rounds to zero has no sign). A non-finite value has no
/// text.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    reason = "rounded weather temperatures fit in i32"
)]
pub fn temperature_text(t: f32) -> String {
    if !t.is_finite() {
        return String::new();
    }
    format!("{}°", t.round() as i32)
}

/// Percent-encodes a query value (everything but the unreserved characters, UTF-8 bytes).
#[must_use]
pub fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            let _ = std::fmt::Write::write_fmt(&mut out, format_args!("%{b:02X}"));
        }
    }
    out
}

/// The geocoding request for a city name (the best hit only).
#[must_use]
pub fn geocode_url(city: &str) -> String {
    format!(
        "{GEOCODING}?name={}&count=1&language=en&format=json",
        percent_encode(city.trim())
    )
}

/// The forecast request for a place: only the current values the island shows.
#[must_use]
pub fn forecast_url(latitude: f64, longitude: f64) -> String {
    format!(
        "{FORECAST}?latitude={latitude:.4}&longitude={longitude:.4}&current=temperature_2m,weather_code,is_day&timezone=auto"
    )
}

/// A place the geocoder found.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    /// Display name the geocoder returned (may be empty).
    pub name: String,
    /// Latitude in degrees.
    pub latitude: f64,
    /// Longitude in degrees.
    pub longitude: f64,
}

/// The weather right now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Observation {
    /// Degrees Celsius.
    pub temp_c: f32,
    /// WMO weather code (see [`condition`]).
    pub code: u8,
    /// Whether it is daytime at the place.
    pub is_day: bool,
}

impl Observation {
    /// "12°" in Celsius.
    #[must_use]
    pub fn text(&self) -> String {
        self.text_in(false)
    }

    /// "12°" in Celsius or "54°" in Fahrenheit.
    #[must_use]
    pub fn text_in(&self, fahrenheit: bool) -> String {
        let t = if fahrenheit {
            self.temp_c * 9.0 / 5.0 + 32.0
        } else {
            self.temp_c
        };
        temperature_text(t)
    }

    /// The glyph for the condition, in Segoe Fluent Icons.
    #[must_use]
    pub fn glyph(&self) -> char {
        glyph(self.code, self.is_day)
    }
}

#[derive(Deserialize)]
struct GeoResponse {
    results: Option<Vec<GeoHit>>,
}

#[derive(Deserialize)]
struct GeoHit {
    name: Option<String>,
    latitude: f64,
    longitude: f64,
}

#[derive(Deserialize)]
struct ForecastResponse {
    current: Option<Current>,
}

#[derive(Deserialize)]
struct Current {
    temperature_2m: Option<f64>,
    weather_code: Option<i64>,
    is_day: Option<i64>,
}

/// The geocoder's answer: the first hit, `None` when the city is unknown (the answer then has no
/// `results`). A hit without believable coordinates is dropped.
pub fn parse_geocode(json: &str) -> anyhow::Result<Option<Place>> {
    let r: GeoResponse = serde_json::from_str(json)?;
    Ok(r.results
        .and_then(|v| v.into_iter().next())
        .filter(|h| {
            h.latitude.is_finite()
                && h.longitude.is_finite()
                && h.latitude.abs() <= 90.0
                && h.longitude.abs() <= 180.0
        })
        .map(|h| Place {
            name: h.name.unwrap_or_default(),
            latitude: h.latitude,
            longitude: h.longitude,
        }))
}

/// The forecast's `current` block. Missing or unbelievable values are errors.
pub fn parse_current(json: &str) -> anyhow::Result<Observation> {
    let r: ForecastResponse = serde_json::from_str(json)?;
    let c = r
        .current
        .ok_or_else(|| anyhow::anyhow!("the answer has no current weather"))?;
    let t = c
        .temperature_2m
        .ok_or_else(|| anyhow::anyhow!("the answer has no temperature"))?;
    let code = c
        .weather_code
        .ok_or_else(|| anyhow::anyhow!("the answer has no weather code"))?;
    anyhow::ensure!(
        t.is_finite() && (-100.0..=70.0).contains(&t),
        "a temperature of {t} degrees is not believable"
    );
    Ok(Observation {
        temp_c: t as f32,
        code: u8::try_from(code).unwrap_or(u8::MAX),
        is_day: c.is_day.unwrap_or(1) != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fast::Set as HashSet;

    #[test]
    fn every_group_has_its_own_words_in_both_languages() {
        for lang in 0..2 {
            let labels: Vec<&str> = GROUPS
                .iter()
                .map(|c| {
                    let label = if lang == 0 {
                        condition_en(*c)
                    } else {
                        condition_zh(*c)
                    };
                    label.unwrap_or_else(|| panic!("{c:?} has no text"))
                })
                .collect();
            assert!(
                labels
                    .iter()
                    .all(|l| !l.trim().is_empty() && l.chars().count() <= 24),
                "{labels:?}"
            );
            let distinct: HashSet<_> = labels.iter().collect();
            assert_eq!(
                distinct.len(),
                GROUPS.len(),
                "two groups share a text: {labels:?}"
            );
        }
        assert_eq!(condition_en(Condition::Unknown), None);
        assert_eq!(condition_zh(Condition::Unknown), None);
    }

    #[test]
    fn every_documented_code_has_words_and_unknown_codes_have_none() {
        for code in [
            0u8, 1, 2, 3, 45, 48, 51, 53, 55, 56, 57, 61, 63, 65, 66, 67, 71, 73, 75, 77, 80, 81,
            82, 85, 86, 95, 96, 99,
        ] {
            assert!(code_label(code).is_some(), "code {code}");
        }
        for code in 0..=255u8 {
            assert_eq!(
                code_label(code).is_some(),
                condition(code) != Condition::Unknown,
                "code {code}"
            );
        }
        for code in [4u8, 10, 44, 100, 255] {
            assert_eq!(code_label(code), None, "code {code}");
        }
        assert_eq!(code_label(61), code_label(65));
        assert_eq!(code_label(45), code_label(48));
        assert_ne!(code_label(61), code_label(80), "rain and showers differ");
        assert_eq!(code_label(0), Some(("Clear", "晴")));
        assert_eq!(
            code_label(96),
            Some(("Thunderstorm with hail", "雷暴伴冰雹"))
        );
    }

    #[test]
    fn a_clear_sky_uses_the_sun_by_day_and_the_moon_by_night() {
        assert_eq!(glyph(0, true), '\u{E706}');
        assert_eq!(glyph(1, false), '\u{EC46}');
        assert_eq!(glyph(2, true), '\u{E753}');
        assert_eq!(glyph(45, true), '\u{EA37}');
        assert_eq!(glyph(61, true), '\u{EB42}');
        assert_eq!(glyph(71, true), '\u{EA38}');
        assert_eq!(glyph(95, true), '\u{E945}');
        assert_eq!(glyph(255, true), '\u{E753}');
    }

    #[test]
    fn temperatures_round_and_zero_has_no_sign() {
        assert_eq!(temperature_text(12.4), "12°");
        assert_eq!(temperature_text(12.6), "13°");
        assert_eq!(temperature_text(-3.2), "-3°");
        assert_eq!(temperature_text(-0.4), "0°");
        assert_eq!(temperature_text(f32::NAN), "");
        assert_eq!(temperature_text(f32::INFINITY), "");
        let o = Observation {
            temp_c: 10.0,
            code: 0,
            is_day: true,
        };
        assert_eq!(o.text(), "10°");
        assert_eq!(o.text_in(true), "50°");
        assert_eq!(o.glyph(), '\u{E706}');
    }

    #[test]
    fn request_urls_escape_the_city_and_keep_four_decimals() {
        assert_eq!(percent_encode("İstanbul, TR"), "%C4%B0stanbul%2C%20TR");
        assert_eq!(
            geocode_url("  New York "),
            "https://geocoding-api.open-meteo.com/v1/search?name=New%20York&count=1&language=en&format=json"
        );
        assert_eq!(
            forecast_url(41.0082, 28.9784),
            "https://api.open-meteo.com/v1/forecast?latitude=41.0082&longitude=28.9784&current=temperature_2m,weather_code,is_day&timezone=auto"
        );
    }

    #[test]
    fn canned_answers_are_read_and_bad_ones_are_errors() {
        let geo = r#"{"results":[{"name":"Liaocheng","latitude":36.45,"longitude":115.98}]}"#;
        let place = parse_geocode(geo).unwrap().unwrap();
        assert_eq!(place.name, "Liaocheng");
        assert!((place.latitude - 36.45).abs() < 1e-9);
        assert_eq!(parse_geocode(r#"{"results":[]}"#).unwrap(), None);
        assert_eq!(
            parse_geocode(r#"{"results":[{"name":"Bad","latitude":91,"longitude":0}]}"#).unwrap(),
            None
        );
        assert!(parse_geocode("not json").is_err());

        let now = r#"{"current":{"temperature_2m":12.4,"weather_code":61,"is_day":1}}"#;
        let o = parse_current(now).unwrap();
        assert!((f64::from(o.temp_c) - 12.4).abs() < 1e-4);
        assert_eq!(o.code, 61);
        assert!(o.is_day);
        assert!(parse_current(r#"{"current":{"temperature_2m":200,"weather_code":0}}"#).is_err());
        assert!(parse_current(r#"{"current":{"temperature_2m":10}}"#).is_err());
        assert!(parse_current("{}").is_err());
        let high =
            parse_current(r#"{"current":{"temperature_2m":10,"weather_code":999}}"#).unwrap();
        assert_eq!(high.code, u8::MAX);
        assert!(high.is_day, "without is_day it reads as daytime");
    }
}
