//! The client table: the one place to edit when YouTube breaks a client.
//! Adapts core/src/youtube/client.rs.

use serde_json::{Value, json};

#[derive(Debug)]
pub struct YtClient {
    pub name: &'static str,
    pub version: &'static str,
    pub id: u32,
    pub user_agent: &'static str,
    /// Extra `context.client` fields; values that parse as integers are sent as numbers.
    pub extra: &'static [(&'static str, &'static str)],
    pub origin: &'static str,
    /// Send `Origin`, `X-Origin` and `Referer`.
    pub browser_headers: bool,
}

pub const WEB_REMIX: YtClient = YtClient {
    name: "WEB_REMIX",
    version: "1.20260707.12.00",
    id: 67,
    user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36",
    extra: &[],
    origin: "https://music.youtube.com",
    browser_headers: true,
};

/// Asked only for locked streams: its links need the player script's challenges solved (see `cipher`).
pub const TV: YtClient = YtClient {
    name: "TVHTML5",
    version: "5.20260707",
    id: 7,
    user_agent: "Mozilla/5.0 (SMART-TV; Linux; Tizen 2.4.0) AppleWebKit/538.1 (KHTML, like Gecko) Version/2.4.0 TV Safari/538.1",
    extra: &[
        ("deviceMake", "Samsung"),
        ("deviceModel", "UKS9800"),
        ("osName", "Tizen"),
        ("osVersion", "2.4.0"),
    ],
    origin: "https://www.youtube.com",
    browser_headers: false,
};

/// Tried in this order. Never IOS or ANDROID: they give only SABR links with no `url`.
pub const PLAYER_CLIENTS: &[YtClient] = &[
    YtClient {
        name: "IOS_PRODUCER",
        version: "0.147.945",
        id: 92,
        user_agent: "com.google.ios.youtubeproducer/0.147.945 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)",
        extra: &[
            ("deviceMake", "Apple"),
            ("deviceModel", "iPhone16,2"),
            ("osName", "iPhone"),
            ("osVersion", "18.3.2.22D82"),
        ],
        origin: "https://www.youtube.com",
        browser_headers: false,
    },
    YtClient {
        name: "VISIONOS",
        version: "1.02",
        id: 101,
        user_agent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15",
        extra: &[
            ("deviceMake", "Apple"),
            ("deviceModel", "RealityDevice17,1"),
            ("osName", "visionOS"),
            ("osVersion", "26.5.23O471"),
        ],
        origin: "https://www.youtube.com",
        browser_headers: false,
    },
    YtClient {
        name: "ANDROID_VR",
        version: "1.65.10",
        id: 28,
        user_agent: "com.google.android.apps.youtube.vr.oculus/1.65.10 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip",
        extra: &[
            ("deviceMake", "Oculus"),
            ("deviceModel", "Quest 3"),
            ("androidSdkVersion", "32"),
            ("osName", "Android"),
            ("osVersion", "12L"),
        ],
        origin: "https://www.youtube.com",
        browser_headers: false,
    },
];

impl YtClient {
    pub fn context(&self, visitor: Option<&str>) -> Value {
        let mut client = json!({
            "clientName": self.name,
            "clientVersion": self.version,
            "hl": "en",
            "gl": "US",
        });
        let map = client.as_object_mut().expect("a json object");
        for (k, v) in self.extra {
            let value = v.parse::<i64>().map_or_else(|_| json!(v), |n| json!(n));
            map.insert((*k).to_string(), value);
        }
        if let Some(v) = visitor {
            map.insert("visitorData".into(), json!(v));
        }
        json!({ "client": client })
    }

    /// Headers for fetching the media itself with this client.
    pub fn stream_headers(&self) -> Vec<(&'static str, String)> {
        let mut h = vec![("User-Agent", self.user_agent.to_string())];
        if self.browser_headers {
            h.push(("Origin", self.origin.to_string()));
            h.push(("Referer", format!("{}/", self.origin)));
        }
        h
    }
}
