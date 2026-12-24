//! 设备定位能力封装。
//!
//! Android 经 `LocationBridge.kt` 直接调用系统 `LocationManager` 触发硬件 GPS
//! （并在室内允许 Fused/Network 兜底）；桌面端返回 `Unsupported`，由前端回退
//! 浏览器 WebView Geolocation API。

#[cfg(target_os = "android")]
mod android;
#[cfg(not(target_os = "android"))]
mod desktop;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CurrentLocation {
    pub latitude: f64,
    pub longitude: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accuracy_m: Option<f64>,
    pub provider: String,
    pub is_wgs84: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum LocationOutcome {
    Ok(CurrentLocation),
    Unsupported,
}

#[cfg(any(target_os = "android", test))]
fn parse_native_location(payload: &str) -> Result<CurrentLocation, String> {
    let location: CurrentLocation =
        serde_json::from_str(payload).map_err(|error| format!("定位结果格式无效：{error}"))?;
    if !location.latitude.is_finite()
        || !location.longitude.is_finite()
        || !(-90.0..=90.0).contains(&location.latitude)
        || !(-180.0..=180.0).contains(&location.longitude)
    {
        return Err("定位返回了无效坐标".to_string());
    }
    Ok(location)
}

pub async fn current_location() -> Result<LocationOutcome, String> {
    #[cfg(target_os = "android")]
    {
        android::current_location().await.map(LocationOutcome::Ok)
    }
    #[cfg(not(target_os = "android"))]
    {
        Ok(desktop::current_location())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_native_location_payload() {
        let payload =
            r#"{"latitude":22.5281,"longitude":113.9402,"accuracyM":8.5,"provider":"gps","isWgs84":true}"#;
        let location = parse_native_location(payload).unwrap();
        assert!((location.latitude - 22.5281).abs() < 1e-9);
        assert!((location.longitude - 113.9402).abs() < 1e-9);
        assert_eq!(location.accuracy_m, Some(8.5));
        assert_eq!(location.provider, "gps");
        assert!(location.is_wgs84);
    }

    #[test]
    fn rejects_out_of_range_or_malformed_native_location() {
        assert!(parse_native_location("not json").is_err());
        assert!(
            parse_native_location(
                r#"{"latitude":95.0,"longitude":113.9,"provider":"gps","isWgs84":true}"#
            )
            .is_err()
        );
        assert!(
            parse_native_location(
                r#"{"latitude":22.5,"longitude":200.0,"provider":"gps","isWgs84":true}"#
            )
            .is_err()
        );
    }

    #[cfg(not(target_os = "android"))]
    #[tokio::test]
    async fn desktop_reports_unsupported_for_native_gps() {
        assert_eq!(current_location().await.unwrap(), LocationOutcome::Unsupported);
    }
}
