//! 请求位置只描述出口的业务配置，不改变代理连接身份或服务系统时区

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RequestLocation {
    pub country: String,
    pub region: String,
    pub city: String,
    pub timezone: chrono_tz::Tz,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidRequestLocation {
    #[error("country must contain two uppercase ASCII letters")]
    Country,
    #[error("region must contain 1–128 characters without control characters")]
    Region,
    #[error("city must contain 1–128 characters without control characters")]
    City,
}

impl Default for RequestLocation {
    fn default() -> Self {
        Self {
            country: "US".to_owned(),
            region: "Ohio".to_owned(),
            city: "Piketon".to_owned(),
            timezone: chrono_tz::America::New_York,
        }
    }
}

impl RequestLocation {
    #[must_use]
    pub fn locale(&self) -> &'static str {
        match self.country.as_str() {
            "GB" => "en-GB",
            "CA" => "en-CA",
            "AU" => "en-AU",
            "NZ" => "en-NZ",
            "IE" => "en-IE",
            "SG" => "en-SG",
            "IN" => "en-IN",
            "PH" => "en-PH",
            "JP" => "ja-JP",
            "KR" => "ko-KR",
            "DE" => "de-DE",
            "AT" => "de-AT",
            "CH" => "de-CH",
            "FR" => "fr-FR",
            "BE" => "fr-BE",
            "ES" => "es-ES",
            "MX" => "es-MX",
            "IT" => "it-IT",
            "NL" => "nl-NL",
            "SE" => "sv-SE",
            "NO" => "nb-NO",
            "DK" => "da-DK",
            "FI" => "fi-FI",
            "PL" => "pl-PL",
            "PT" => "pt-PT",
            "BR" => "pt-BR",
            "HK" => "zh-HK",
            "TW" => "zh-TW",
            "CN" => "zh-CN",
            "TR" => "tr-TR",
            "RU" => "ru-RU",
            "UA" => "uk-UA",
            "TH" => "th-TH",
            "VN" => "vi-VN",
            "ID" => "id-ID",
            "MY" => "ms-MY",
            "IL" => "he-IL",
            "AE" => "ar-AE",
            "SA" => "ar-SA",
            _ => "en-US",
        }
    }

    pub fn validate(&self) -> Result<(), InvalidRequestLocation> {
        if self.country.len() != 2 || !self.country.bytes().all(|byte| byte.is_ascii_uppercase()) {
            return Err(InvalidRequestLocation::Country);
        }
        for (value, error) in [
            (&self.region, InvalidRequestLocation::Region),
            (&self.city, InvalidRequestLocation::City),
        ] {
            // 先检查原始输入，避免 trim 掩盖首尾的换行和其他控制字符
            if value.chars().any(char::is_control)
                || value.trim().is_empty()
                || value.trim().chars().count() > 128
            {
                return Err(error);
            }
        }
        Ok(())
    }

    pub fn normalized(mut self) -> Result<Self, InvalidRequestLocation> {
        self.validate()?;
        self.region = self.region.trim().to_owned();
        self.city = self.city.trim().to_owned();
        Ok(self)
    }
}

#[cfg(test)]
#[test]
fn locale_uses_the_exit_country() {
    for (country, expected) in [
        ("JP", "ja-JP"),
        ("DE", "de-DE"),
        ("SG", "en-SG"),
        ("US", "en-US"),
        ("XX", "en-US"),
    ] {
        let location = RequestLocation {
            country: country.to_owned(),
            ..RequestLocation::default()
        };
        assert_eq!(location.locale(), expected);
    }
}
