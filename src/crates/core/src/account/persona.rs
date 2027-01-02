use serde::{Deserialize, Serialize};

pub trait AccountOsLocker: Send + Sync + std::fmt::Debug {
    fn try_lock_auto_os_persona(&self, id: &super::ProviderAccountId, os: ClientOsFamily);
}

pub fn infer_os_from_operation(operation: &crate::operation::Operation) -> Option<ClientOsFamily> {
    use serde_json::Value;

    fn text(value: &Value) -> Option<&str> {
        value.as_str().or_else(|| {
            value.as_array()?.iter().find_map(|block| {
                block.as_str().or_else(|| block.get("text")?.as_str())
            })
        })
    }

    let crate::operation::Operation::Generate(request) = operation else {
        return None;
    };
    let body = request.protocol_payload().body();
    let first = body.get("system").and_then(text)
        .or_else(|| body.get("instructions").and_then(text))
        .or_else(|| text(body.get("systemInstruction")?.get("parts")?))
        .or_else(|| {
            let input = body.get("messages").or_else(|| body.get("input")).or_else(|| body.get("contents"))?;
            input.as_str().or_else(|| input.as_array()?.iter().find_map(|turn| {
                if !matches!(turn.get("role").and_then(Value::as_str), Some("user" | "system") | None) {
                    return None;
                }
                text(turn.get("content").or_else(|| turn.get("parts"))?)
            }))
        })?;
    let prefix = first[..first.floor_char_boundary(4096)].to_ascii_lowercase();
    if prefix.contains("powershell") || prefix.contains("c:\\users\\") {
        Some(ClientOsFamily::Windows)
    } else if prefix.contains("/users/")
        && ["darwin", "zsh", "macos"].iter().any(|marker| prefix.contains(marker))
    {
        Some(ClientOsFamily::Macos)
    } else if prefix.contains("/home/") && prefix.contains("linux") {
        Some(ClientOsFamily::Linux)
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientOsFamily {
    Windows,
    Macos,
    Linux,
}

impl ClientOsFamily {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Macos => "macos",
            Self::Linux => "linux",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::Windows, Self::Macos, Self::Linux]
            .into_iter()
            .find(|os| os.as_str() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(tag = "mode", content = "os", rename_all = "snake_case", deny_unknown_fields)]
pub enum AccountOsPersona {
    Auto(Option<ClientOsFamily>),
    Pinned(ClientOsFamily),
}

// An unlocked persona omits the optional OS rather than emitting a null OS.
impl Serialize for AccountOsPersona {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let os = self.effective_os();
        let mut fields = serializer.serialize_struct("AccountOsPersona", 1 + usize::from(os.is_some()))?;
        let mode = match self {
            Self::Auto(_) => "auto",
            Self::Pinned(_) => "pinned",
        };
        fields.serialize_field("mode", mode)?;
        if let Some(os) = os {
            fields.serialize_field("os", &os)?;
        }
        fields.end()
    }
}

impl Default for AccountOsPersona {
    fn default() -> Self {
        Self::Auto(None)
    }
}

impl AccountOsPersona {
    pub const fn effective_os(self) -> Option<ClientOsFamily> {
        match self {
            Self::Auto(os) => os,
            Self::Pinned(os) => Some(os),
        }
    }

    pub const fn needs_auto_lock(self) -> bool {
        matches!(self, Self::Auto(None))
    }

    pub const fn to_db_str(self) -> &'static str {
        match self {
            Self::Auto(None) => "auto",
            Self::Auto(Some(ClientOsFamily::Windows)) => "auto:windows",
            Self::Auto(Some(ClientOsFamily::Macos)) => "auto:macos",
            Self::Auto(Some(ClientOsFamily::Linux)) => "auto:linux",
            Self::Pinned(os) => os.as_str(),
        }
    }

    pub fn from_db_str(value: &str) -> Option<Self> {
        if value == "auto" {
            Some(Self::Auto(None))
        } else if let Some(os) = value.strip_prefix("auto:") {
            Some(Self::Auto(Some(ClientOsFamily::parse(os)?)))
        } else {
            ClientOsFamily::parse(value).map(Self::Pinned)
        }
    }
}

#[test]
fn inference_is_read_only_and_bounded_to_the_first_text() {
    use crate::operation::{GenerateRequest, Operation, ProtocolPayload};
    let beyond_limit = format!("{}PowerShell", "a".repeat(4096));
    for (text, os) in [
        ("PowerShell", Some(ClientOsFamily::Windows)),
        (r"C:\Users\dev", Some(ClientOsFamily::Windows)),
        ("zsh /Users/dev", Some(ClientOsFamily::Macos)),
        ("Linux /home/dev", Some(ClientOsFamily::Linux)),
        ("/home/dev", None),
        (beyond_limit.as_str(), None),
    ] {
        let body = serde_json::json!({"messages":[{"role":"user","content":[{"text":text},{"text":"PowerShell"}]}]});
        let payload = ProtocolPayload::json_object("claude", body.as_object().unwrap().clone()).unwrap();
        let operation = Operation::Generate(GenerateRequest::from_protocol_payload(payload));
        assert_eq!(infer_os_from_operation(&operation), os);
        let Operation::Generate(request) = operation else { unreachable!() };
        assert_eq!(request.protocol_payload().body(), body.as_object().unwrap());
    }
}

