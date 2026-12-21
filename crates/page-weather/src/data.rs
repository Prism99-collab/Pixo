use pixo_core::{
    http::{self, Request},
    time,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use windows::Win32::Globalization::{
    GetLocaleInfoW, LOCALE_IMEASURE, LOCALE_ITIME, LOCALE_USER_DEFAULT,
};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct State {
    pub place: Option<Place>,
    pub fahrenheit: Option<bool>,
    pub last: Option<Forecast>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Place {
    pub name: String,
    pub region: Option<String>,
    pub country: Option<String>,
    pub lat: f64,
    pub lon: f64,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Forecast {
    pub current: Now,
    #[serde(default)]
    pub current_at: String,
    pub hours: Vec<Hour>,
    pub days: Vec<Day>,
    pub fetched_utc: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Now {
    pub temp: f64,
    pub feels: f64,
    pub humidity: i32,
    pub wind: f64,
    pub code: i32,
    pub is_day: bool,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Hour {
    #[serde(default)]
    pub wind: Option<f64>,
    #[serde(default)]
    pub humidity: Option<i32>,
    pub at: String,
    pub temp: f64,
    pub code: i32,
    pub rain: i32,
    pub is_day: bool,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Day {
    pub date: String,
    pub code: i32,
    pub max: f64,
    pub min: f64,
    pub rain: i32,
}

pub fn twelve_hour() -> bool {
    let mut buf = [0; 4];
    unsafe { GetLocaleInfoW(LOCALE_USER_DEFAULT, LOCALE_ITIME, Some(&mut buf)) > 0 && buf[0] == 48 }
}
pub fn regional_fahrenheit() -> bool {
    let mut buf = [0; 4];
    unsafe {
        GetLocaleInfoW(LOCALE_USER_DEFAULT, LOCALE_IMEASURE, Some(&mut buf)) > 0 && buf[0] == 49
    }
}
pub fn label(code: i32) -> &'static str {
    match code {
        0 => "Clear sky",
        1 => "Mostly clear",
        2 => "Partly cloudy",
        45 | 48 => "Fog",
        51..=57 => "Drizzle",
        61..=67 => "Rain",
        71..=77 => "Snow",
        80..=82 => "Showers",
        85 | 86 => "Snow showers",
        95.. => "Thunderstorm",
        _ => "Cloudy",
    }
}
pub fn wind(kmh: f64, unit: &str, f: bool) -> String {
    match unit {
        "ms" => format!("{:.0} m/s", kmh / 3.6),
        "kn" => format!("{:.0} kn", kmh * 0.539957),
        "mph" => format!("{:.0} mph", kmh * 0.621371),
        "kmh" => format!("{kmh:.0} km/h"),
        _ if f => format!("{:.0} mph", kmh * 0.621371),
        _ => format!("{kmh:.0} km/h"),
    }
}
pub(super) fn read(url: &str) -> Option<Value> {
    let r = http::send(
        &Request::get(url)
            .header("Accept-Encoding", "identity")
            .timeout(10000),
    )
    .ok()?;
    if !r.ok() {
        return None;
    }
    r.json().ok()
}
pub fn search(name: &str) -> Option<Vec<Place>> {
    let url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=5&language={}&format=json",
        http::url_encode(name.trim()),
        pixo_core::loc::language()
    );
    let data = read(&url)?;
    Some(
        data["results"]
            .as_array()
            .into_iter()
            .flatten()
            .take(5)
            .filter_map(|v| {
                Some(Place {
                    name: v["name"].as_str().unwrap_or(name).into(),
                    country: v["country"].as_str().map(String::from),
                    region: v["admin1"].as_str().map(String::from),
                    lat: v["latitude"].as_f64()?,
                    lon: v["longitude"].as_f64()?,
                })
            })
            .collect(),
    )
}
pub fn fetch(p: &Place) -> Option<Forecast> {
    let url=format!("https://api.open-meteo.com/v1/forecast?latitude={:.4}&longitude={:.4}&current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code,is_day&hourly=temperature_2m,wind_speed_10m,relative_humidity_2m,weather_code,precipitation_probability,is_day&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max&timezone=auto&forecast_days=14",p.lat,p.lon);
    parse(&read(&url)?)
}
fn parse(data: &Value) -> Option<Forecast> {
    let c = &data["current"];
    let current_at = c["time"].as_str()?.get(..13)?.to_owned();
    let i = |v: &Value| v.as_f64().map(|x| x.round() as i32);
    let current = Now {
        temp: c["temperature_2m"].as_f64()?,
        feels: c["apparent_temperature"].as_f64()?,
        humidity: i(&c["relative_humidity_2m"])?,
        wind: c["wind_speed_10m"].as_f64()?,
        code: i(&c["weather_code"])?,
        is_day: i(&c["is_day"])? == 1,
    };
    let h = &data["hourly"];
    let hours = h["time"]
        .as_array()?
        .iter()
        .enumerate()
        .filter_map(|(k, time)| {
            let at = time.as_str()?;
            at.get(..13)?;
            Some(Hour {
                at: at.into(),
                wind: h["wind_speed_10m"][k].as_f64(),
                humidity: i(&h["relative_humidity_2m"][k]),
                temp: h["temperature_2m"][k].as_f64()?,
                code: i(&h["weather_code"][k])?,
                rain: i(&h["precipitation_probability"][k]).unwrap_or(0),
                is_day: i(&h["is_day"][k])? == 1,
            })
        })
        .take(336)
        .collect();
    let d = &data["daily"];
    let days: Vec<_> = d["time"]
        .as_array()?
        .iter()
        .take(14)
        .enumerate()
        .map_while(|(k, date)| {
            Some(Day {
                date: date.as_str()?.into(),
                min: d["temperature_2m_min"][k].as_f64()?,
                max: d["temperature_2m_max"][k].as_f64()?,
                code: i(&d["weather_code"][k])?,
                rain: i(&d["precipitation_probability_max"][k]).unwrap_or(0),
            })
        })
        .collect();
    if days.is_empty() {
        return None;
    }
    Some(Forecast {
        current,
        current_at,
        hours,
        days,
        fetched_utc: time::iso_utc(time::now_unix()),
    })
}
pub fn sample() -> State {
    let codes = [2, 0, 1, 61, 80, 3, 2, 2, 1, 45, 95, 3, 0, 2];
    let days = (0..14)
        .map(|n| Day {
            date: format!("2026-05-{:02}", n + 1),
            min: 14. + (n % 3) as f64,
            max: [23., 25., 26., 21., 20., 22., 24.][n % 7],
            code: codes[n],
            rain: if codes[n] > 40 { 65 } else { 5 },
        })
        .collect();
    let hours = (0..336)
        .map(|n| Hour {
            wind: Some(12.),
            humidity: Some(64),
            at: format!("2026-05-{:02}T{:02}:00", n / 24 + 1, n % 24),
            temp: 19. + 4. * ((n as f64 - 14.) * std::f64::consts::PI / 12.).cos(),
            code: codes[n / 24],
            rain: 5,
            is_day: (7..20).contains(&(n % 24)),
        })
        .collect();
    State {
        place: Some(Place {
            name: "Casablanca".into(),
            ..Default::default()
        }),
        fahrenheit: Some(false),
        last: Some(Forecast {
            current_at: "2026-05-01T12".into(),
            current: Now {
                temp: 22.,
                feels: 23.,
                humidity: 64,
                wind: 12.,
                code: 2,
                is_day: true,
            },
            hours,
            days,
            fetched_utc: "2026-05-01T11:00:00Z".into(),
        }),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn current_hour_and_partial_days() {
        let data = serde_json::json!({"current":{"time":"2026-06-01T11:45","temperature_2m":20,"apparent_temperature":21,"relative_humidity_2m":60,"wind_speed_10m":16,"weather_code":0,"is_day":1},"hourly":{"time":["2026-06-01T10:00","2026-06-01T11:00","2026-06-01T12:00"],"temperature_2m":[18,20,null],"weather_code":[0,0,0],"is_day":[1,1,1]},"daily":{"time":["2026-06-01","2026-06-02"],"temperature_2m_max":[22,null],"temperature_2m_min":[14,13],"weather_code":[1,0]}});
        let f = parse(&data).unwrap();
        assert_eq!(f.hours.len(), 2);
        assert_eq!(f.current_at, "2026-06-01T11");
        assert_eq!(f.hours[1].temp, 20.);
        assert_eq!(f.days.len(), 1);
    }
    #[test]
    #[ignore = "requires public Open-Meteo endpoints"]
    fn live_sample_city() {
        let places = search("Casablanca").expect("geocoding request");
        let forecast = fetch(places.first().expect("city match")).expect("forecast request");
        assert!(forecast.current.temp.is_finite());
        assert!(!forecast.hours.is_empty() && forecast.days.len() >= 7);
    }

    #[test]
    fn cache_and_units() {
        let v = serde_json::to_value(sample()).unwrap();
        assert_eq!(v["Last"]["Current"]["IsDay"], true);
        assert_eq!(wind(36., "ms", false), "10 m/s");
        assert_eq!(wind(36., "auto", true), "22 mph");
    }
}

/// The forecast as plain text for the AI: `place` named, else the Weather page's saved city. BLOCKS on the network.
pub fn report(place: &str) -> Result<String, String> {
    let place = if place.trim().is_empty() {
        pixo_core::store::load::<State>("weather.json").and_then(|s| s.place).ok_or("No city is saved on the Weather page: name one.")?
    } else {
        search(place).and_then(|v| v.into_iter().next()).ok_or_else(|| format!("No place called “{}” was found.", place.trim()))?
    };
    let f = fetch(&place).ok_or("The forecast couldn't be loaded right now.")?;
    let c = &f.current;
    let mut out = format!(
        "{}{}: now {:.0}°C (feels {:.0}°C), {}, humidity {}%, wind {:.0} km/h\n",
        place.name,
        place.country.as_deref().map(|c| format!(", {c}")).unwrap_or_default(),
        c.temp, c.feels, label(c.code), c.humidity, c.wind
    );
    let rain: Vec<String> = f.hours.iter().filter(|h| h.at.as_str() >= f.current_at.as_str()).take(12).filter(|h| h.rain >= 40).map(|h| format!("{}h {}%", h.at.get(11..13).unwrap_or(""), h.rain)).collect();
    if !rain.is_empty() {
        out.push_str(&format!("Rain likely in the next 12 h: {}\n", rain.join(", ")));
    }
    for d in f.days.iter().take(7) {
        out.push_str(&format!("{}: {:.0}°C / {:.0}°C, {}, rain {}%\n", d.date, d.min, d.max, label(d.code), d.rain));
    }
    Ok(out)
}

#[test]
#[ignore = "reads open-meteo.com"]
fn live_report() {
    let r = report("Casablanca").unwrap();
    println!("{r}");
    assert!(r.starts_with("Casablanca") && r.lines().count() >= 8);
}
