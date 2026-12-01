//! Request facts derived from the accepted socket, never from an arbitrary forwarded address.
use axum::http::{HeaderMap, Method};
use ipnet::IpNet;
use serde_json::{Value, json};
use std::net::IpAddr;
use url::{Host, Url};

const DEFAULT_NETWORKS: &[&str] = &["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "fc00::/7"];
const FORWARDED: &[&str] = &[
    "forwarded",
    "via",
    "x-forwarded-for",
    "x-forwarded-host",
    "x-forwarded-proto",
    "x-forwarded-port",
    "x-forwarded-server",
    "x-original-forwarded-for",
    "x-real-ip",
    "x-client-ip",
    "x-cluster-client-ip",
    "cf-connecting-ip",
    "true-client-ip",
    "fastly-client-ip",
];

pub(super) fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

fn unique(headers: &HeaderMap, name: &str) -> Option<String> {
    let mut values = headers.get_all(name).iter();
    let first = values.next()?.to_str().ok()?;
    values.next().is_none().then(|| first.to_owned())
}

fn normalize(ip: IpAddr) -> IpAddr {
    ip.to_canonical()
}

/// Whether an address is a private LAN address: IPv4 `10/8`, `172.16/12` and `192.168/16`, IPv6
/// `fc00::/7` and `fe80::/10`, and their IPv4-mapped forms (canonical here already).
///
/// `trusted_networks` is operator input and [`parse_range`] accepts public CIDRs, so range
/// membership alone says only that the operator listed the range, never that the peer is on the
/// owner's own network. A destructive change asks this fact too (REVIEW-r15a B1): a listed public
/// range must not let a signed-in peer delete, purge, spend or save over plain HTTP.
fn private_lan(ip: IpAddr) -> bool {
    match normalize(ip) {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168)
        }
        IpAddr::V6(ip) => {
            let [a, b, ..] = ip.octets();
            a & 0xfe == 0xfc || (a == 0xfe && b & 0xc0 == 0x80)
        }
    }
}

fn host(headers: &HeaderMap) -> Option<Url> {
    Url::parse(&format!("http://{}", unique(headers, "host")?)).ok()
}

fn loopback_host(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(value)) => value == "localhost" || value.ends_with(".localhost"),
        Some(Host::Ipv4(value)) => value.is_loopback(),
        Some(Host::Ipv6(value)) => normalize(value.into()).is_loopback(),
        None => false,
    }
}

fn same_host(a: &Url, b: &Url) -> bool {
    a.host() == b.host() && a.port() == b.port()
}

pub(super) fn origin_allowed(headers: &HeaderMap) -> bool {
    if !headers.contains_key("origin") {
        return true;
    }
    let Some(raw) = unique(headers, "origin") else {
        return false;
    };
    if raw.is_empty() {
        return true;
    }
    let (Ok(origin), Some(host)) = (Url::parse(&raw), host(headers)) else {
        return false;
    };
    matches!(origin.scheme(), "http" | "https")
        && (same_host(&origin, &host)
            || (loopback_host(&origin) && loopback_host(&host) && origin.port() == host.port()))
}

pub(super) fn local_access(headers: &HeaderMap, peer: IpAddr) -> bool {
    normalize(peer).is_loopback()
        && host(headers).is_some_and(|url| loopback_host(&url))
        && origin_allowed(headers)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Transport {
    Encrypted,
    Loopback,
    Plain,
}

impl Transport {
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Encrypted => "encrypted",
            Self::Loopback => "loopback",
            Self::Plain => "plain",
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Network {
    pub(super) trust: bool,
    pub(super) ranges: Vec<IpNet>,
    pub(super) origin: Option<String>,
    proxy: Proxy,
}

#[derive(Clone, Default)]
enum Proxy {
    #[default]
    None,
    Loopback,
    Lan(Vec<IpAddr>),
}

fn parse_range(raw: &str) -> Option<IpNet> {
    if raw.trim() != raw || raw.len() > 64 {
        return None;
    }
    let range = match raw.split_once('/') {
        Some((address, prefix)) => {
            let ip: IpAddr = address.parse().ok()?;
            if prefix.is_empty()
                || prefix.len() > 3
                || !prefix.bytes().all(|byte| byte.is_ascii_digit())
            {
                return None;
            }
            let prefix: u8 = prefix.parse().ok()?;
            match ip {
                IpAddr::V6(ip) if prefix >= 96 && ip.to_ipv4_mapped().is_some() => {
                    IpNet::new(IpAddr::V4(ip.to_ipv4_mapped()?), prefix - 96).ok()?
                }
                _ => IpNet::new(ip, prefix).ok()?,
            }
        }
        None => IpNet::from(normalize(raw.parse().ok()?)),
    }
    .trunc();
    let prefix = range.prefix_len();
    match range.addr() {
        IpAddr::V4(ip) if prefix >= 8 && !ip.is_loopback() => Some(range),
        IpAddr::V6(ip)
            if !ip.is_loopback()
                && ip.to_ipv4_mapped().is_none()
                && (prefix >= 48 || (prefix >= 7 && ip.octets()[0] & 0xfe == 0xfc)) =>
        {
            Some(range)
        }
        _ => None,
    }
}

fn default_ranges() -> impl Iterator<Item = IpNet> {
    DEFAULT_NETWORKS
        .iter()
        .filter_map(|value| parse_range(value))
}

fn lan_proxy(raw: &Value) -> Option<Proxy> {
    let values = raw.as_array()?;
    if !(1..=8).contains(&values.len()) {
        return None;
    }
    // An unknown interface inventory must not confer proxy trust.
    let own = if_addrs::get_if_addrs().ok()?;
    let addresses = values
        .iter()
        .map(|value| {
            let ip = normalize(value.as_str()?.parse().ok()?);
            (!ip.is_unspecified()
                && !ip.is_loopback()
                && default_ranges().any(|range| range.contains(&ip))
                && !own.iter().any(|item| normalize(item.ip()) == ip))
            .then_some(ip)
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Proxy::Lan(addresses))
}

impl Network {
    pub(super) fn from_config(network: &Value, tls: &Value) -> Self {
        let mut ranges = Vec::new();
        match &network["trusted_networks"] {
            Value::Null => ranges.extend(default_ranges()),
            Value::Array(values) => {
                for range in values
                    .iter()
                    .take(64)
                    .filter_map(|value| parse_range(value.as_str()?))
                {
                    if !ranges.contains(&range) {
                        ranges.push(range);
                    }
                }
            }
            Value::String(value) => ranges.extend(parse_range(value)),
            _ => {}
        }
        let origin = tls["public_origin"]
            .as_str()
            .filter(|value| value.len() <= 512)
            .and_then(|value| Url::parse(value).ok())
            .filter(|url| {
                url.scheme() == "https"
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.path() == "/"
                    && url.query().is_none()
                    && url.fragment().is_none()
            })
            .map(|url| url.origin().ascii_serialization());
        let proxy = match tls["trusted_proxy"].as_str() {
            Some("tailscale-serve" | "loopback-https-proxy") => Proxy::Loopback,
            Some("lan-https-proxy") => {
                lan_proxy(&tls["trusted_proxy_addresses"]).unwrap_or_default()
            }
            _ => Proxy::None,
        };
        Self {
            trust: network["trust_local_network"] == true,
            ranges,
            origin,
            proxy,
        }
    }

    pub(super) fn connection(&self, headers: &HeaderMap, peer: IpAddr, tls: bool) -> Connection {
        let peer = normalize(peer);
        let local = peer.is_loopback();
        let lan_proxy = matches!(&self.proxy, Proxy::Lan(addresses) if addresses.contains(&peer));
        let proxy_hop = lan_proxy || (local && matches!(self.proxy, Proxy::Loopback));
        let forwarded = FORWARDED.iter().any(|name| headers.contains_key(*name));
        let client_header = headers
            .get_all("x-forwarded-for")
            .iter()
            .next_back()
            .and_then(|value| value.to_str().ok());
        let via_proxy = proxy_hop && headers.contains_key("x-forwarded-for");
        let client = client_header
            .and_then(|value| value.rsplit(',').next()?.trim().parse::<IpAddr>().ok())
            .map(normalize);
        let proto = unique(headers, "x-forwarded-proto").as_deref() == Some("https");
        let direct_loopback =
            local && !forwarded && host(headers).is_some_and(|url| loopback_host(&url));
        let trusted = self.trust
            && !local
            && !lan_proxy
            && !forwarded
            && self.ranges.iter().any(|range| range.contains(&peer));
        let lan_encrypted = proto && client.is_some();
        let encrypted = tls
            || if lan_proxy {
                lan_encrypted
            } else {
                proxy_hop && proto
            };
        let transport = if encrypted {
            Transport::Encrypted
        } else if direct_loopback {
            Transport::Loopback
        } else {
            Transport::Plain
        };
        Connection {
            peer,
            client,
            lan_proxy,
            via_proxy,
            direct_loopback,
            trusted,
            transport,
            secure: if lan_proxy {
                tls || lan_encrypted
            } else {
                encrypted || trusted || direct_loopback
            },
            lan_encrypted,
        }
    }
}

pub(super) struct Connection {
    pub(super) peer: IpAddr,
    client: Option<IpAddr>,
    pub(super) lan_proxy: bool,
    pub(super) via_proxy: bool,
    pub(super) direct_loopback: bool,
    /// The peer itself is inside `trusted_networks` with `trust_local_network` on.
    pub(super) trusted: bool,
    pub(super) transport: Transport,
    pub(super) secure: bool,
    lan_encrypted: bool,
}

impl Connection {
    /// The peer's standing for a destructive change (AU-1): inside `trusted_networks` with
    /// `trust_local_network` on, and itself a private LAN address. Membership alone is not
    /// enough, because the operator's range list may name a public CIDR (REVIEW-r15a B1).
    pub(super) fn destructive_trust(&self) -> bool {
        self.trusted && private_lan(self.peer)
    }

    pub(super) fn description(&self) -> Value {
        if self.lan_proxy {
            return json!({"peer": self.client.map_or_else(|| "unknown".into(), |ip| ip.to_string()),
                "trusted": false, "proxied": true});
        }
        json!({"peer":self.peer.to_string(),"trusted":self.trusted})
    }

    pub(super) fn client_address(&self) -> Option<String> {
        if self.via_proxy {
            Some(
                self.client
                    .map_or_else(|| "invalid".into(), |ip| ip.to_string()),
            )
        } else {
            Some(self.peer.to_string())
        }
    }

    /// A credential minted on a strong transport may not travel to a weaker one.
    ///
    /// The transport a session was signed in over is a floor, not a note: a session born on
    /// loopback or over TLS is refused from a plain hop, so a captured cookie is not a bearer
    /// token for the whole LAN for the session's lifetime (AUTH-AUDIT F1). A session born on a
    /// plain trusted-LAN hop keeps working there, and from loopback or TLS.
    pub(super) fn credential_allowed(&self, recorded: Option<&str>) -> bool {
        if self.lan_proxy
            && !(self.lan_encrypted && matches!(recorded, Some("encrypted" | "loopback")))
        {
            return false;
        }
        match recorded {
            Some("loopback" | "encrypted") => {
                matches!(self.transport, Transport::Loopback | Transport::Encrypted)
            }
            _ => true,
        }
    }

    pub(super) fn client_key(&self) -> String {
        let address = if self.via_proxy {
            self.client
        } else {
            Some(self.peer)
        };
        let key = match address {
            Some(IpAddr::V6(ip)) if !ip.is_loopback() => {
                let network = u128::from(ip) & (u128::MAX << 72);
                format!("{}/56", std::net::Ipv6Addr::from(network))
            }
            Some(ip) => ip.to_string(),
            None => "invalid".into(),
        };
        if self.via_proxy {
            format!("proxy:{key}")
        } else {
            key
        }
    }
}

pub(super) fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = header(headers, "authorization")?.trim();
    let end = value.find(char::is_whitespace).unwrap_or(value.len());
    value[..end]
        .eq_ignore_ascii_case("bearer")
        .then(|| value[end..].trim())
}

pub(super) fn get(method: &Method) -> bool {
    *method == Method::GET || *method == Method::HEAD
}

pub(super) fn public(method: &Method, path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    (get(method)
        && matches!(
            lower.as_str(),
            "/api/health" | "/api/auth/check" | "/api/auth/setup"
        ))
        || (*method == Method::POST
            && matches!(
                lower.as_str(),
                "/api/auth/login" | "/api/auth/setup" | "/api/auth/devices/pair"
            ))
}

pub(super) fn device_scope(method: &Method, path: &str) -> bool {
    if get(method) {
        if matches!(
            path,
            "/api/accounts/dashboard"
                | "/api/claude/desktop-profiles"
                | "/api/antigravity/profiles"
                | "/api/bar/auth"
                | "/api/auth/devices/me"
                | "/api/store/status"
        ) {
            return true;
        }
        // The usage routes a device may read, named one by one (the table's own device rows): the
        // prefix rule here made every future `/api/usage/<word>` or `/api/cost/<word>`
        // device-readable the day it was mounted, with no edit in this file and no failing test.
        // `/api/cost/` goes with the rule: no route is mounted under it.
        return matches!(
            path,
            "/api/usage/history" | "/api/usage/at" | "/api/usage/burn"
        );
    }
    if *method == Method::POST {
        return path == "/api/auth/devices/me/rotate"
            || path
                .strip_prefix("/api/claude/desktop-profiles/")
                .and_then(|suffix| suffix.strip_suffix("/open"))
                .is_some_and(|id| !id.is_empty() && !id.contains('/'));
    }
    *method == Method::DELETE && path == "/api/auth/devices/me"
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn origins_allow_loopback_aliases_only_on_the_same_port() {
        let mut headers = HeaderMap::new();
        headers.insert("host", "127.0.0.1:1234".parse().unwrap());
        for (value, expected) in [
            ("http://localhost:1234", true),
            ("https://a.localhost:1234", true),
            ("http://localhost:4444", false),
            ("file://localhost:1234", false),
            ("null", false),
            ("https://other.example:1234", false),
        ] {
            headers.insert("origin", value.parse().unwrap());
            assert_eq!(origin_allowed(&headers), expected, "{value}");
        }
    }

    /// The device scope's usage set is closed: it names exactly the usage rows the table gives a
    /// device role, and nothing else under `/api/usage/` or `/api/cost/` (the prefix rule it
    /// replaced admitted any single lowercase word, so a future route became device-readable the
    /// day it was mounted).
    #[test]
    fn the_device_usage_scope_is_the_tables_own_device_rows() {
        let table: Vec<Value> = serde_json::from_str(crate::table::ROUTES).unwrap();
        let device_rows: Vec<String> = table
            .iter()
            .filter(|row| {
                let path = row["path"].as_str().unwrap_or_default();
                (path.starts_with("/api/usage/") || path.starts_with("/api/cost/"))
                    && row["roles"]
                        .as_array()
                        .is_some_and(|roles| roles.iter().any(|role| role == "device"))
            })
            .map(|row| row["path"].as_str().unwrap().to_owned())
            .collect();
        assert!(
            !device_rows.is_empty(),
            "the table names its device usage rows"
        );
        for path in &device_rows {
            assert!(device_scope(&Method::GET, path), "{path} is a device row");
        }
        // The other direction: nothing else under those prefixes is admitted, mounted or not.
        for path in [
            "/api/usage/",
            "/api/usage/export",
            "/api/usage/burn/all",
            "/api/cost/anything",
        ] {
            assert!(
                !device_scope(&Method::GET, path),
                "{path} is not a device row"
            );
        }
        // A body on a device route is still not a read.
        assert!(!device_scope(&Method::POST, "/api/usage/history"));
    }

    /// REVIEW-r15a B1: the operator's `trusted_networks` accepts public CIDRs, and membership alone
    /// used to make a peer `trusted` — which the destructive predicate then accepted. The socket
    /// policy decides: membership *and* a private LAN address, or no destructive trust. Public and
    /// CGNAT ranges never qualify however they were listed; a private peer outside the ranges does
    /// not either.
    #[test]
    fn a_listed_public_range_never_confers_destructive_trust() {
        let mut headers = HeaderMap::new();
        headers.insert("host", "aac.test".parse().unwrap());
        let listed = |ranges: Value| {
            Network::from_config(
                &json!({"trust_local_network": true, "trusted_networks": ranges}),
                &Value::Null,
            )
        };
        // a public IPv4 range, a public IPv6 range and CGNAT, all listed by the operator
        let public = listed(json!(["203.0.113.0/24", "2001:db8::/48", "100.64.0.0/10"]));
        for peer in ["203.0.113.7", "2001:db8::7", "100.64.0.7"] {
            let connection = public.connection(&headers, peer.parse().unwrap(), false);
            assert!(
                connection.trusted,
                "{peer} is inside the listed range, so the credential rules still see it as secure"
            );
            assert!(
                !connection.destructive_trust(),
                "{peer} is not a private LAN address, so it carries no destructive change"
            );
        }
        // the owner's networks: the default list, and the IPv4-mapped spellings of a peer
        let default_networks =
            Network::from_config(&json!({"trust_local_network": true}), &Value::Null);
        for peer in [
            "10.1.2.3",
            "172.16.0.9",
            "172.31.255.254",
            "192.168.1.50",
            "fd00::1",
            "::ffff:192.168.1.50",
            "::ffff:10.1.2.3",
        ] {
            let connection = default_networks.connection(&headers, peer.parse().unwrap(), false);
            assert!(
                connection.destructive_trust(),
                "{peer} is a private LAN address inside the trusted networks"
            );
        }
        // link-local IPv6 is private LAN for the rule, but `parse_range` refuses a link-local range,
        // so a listed fe80::/10 never becomes a trust range at all
        assert!(private_lan("fe80::1".parse().unwrap()));
        let link_local = listed(json!(["fe80::/10"]));
        let connection = link_local.connection(&headers, "fe80::1".parse().unwrap(), false);
        assert!(!connection.trusted && !connection.destructive_trust());
        // the rule's own list, whatever the operator configured
        for peer in ["10.0.0.0", "172.16.0.0", "192.168.0.0", "fc00::", "fdff::1"] {
            assert!(private_lan(peer.parse().unwrap()), "{peer} is private LAN");
        }
        for peer in [
            "11.0.0.1",
            "172.32.0.1",
            "192.169.0.1",
            "100.64.0.1",
            "2001:db8::1",
        ] {
            assert!(
                !private_lan(peer.parse().unwrap()),
                "{peer} is not private LAN"
            );
        }
        // a private-looking neighbour of a listed public range is not private LAN either
        for peer in ["172.32.0.9", "192.169.1.50", "11.0.0.1"] {
            let neighbour = listed(json!(["172.32.0.0/16", "192.169.0.0/16", "11.0.0.0/8"]));
            let connection = neighbour.connection(&headers, peer.parse().unwrap(), false);
            assert!(connection.trusted, "{peer} is inside the listed range");
            assert!(
                !connection.destructive_trust(),
                "{peer} is outside 10/8, 172.16/12 and 192.168/16"
            );
        }
        // trust off: a private peer has nothing to carry a destructive change on
        let off = Network::from_config(&json!({"trust_local_network": false}), &Value::Null);
        assert!(
            !off.connection(&headers, "192.168.1.50".parse().unwrap(), false)
                .destructive_trust()
        );
    }

    #[test]
    fn plain_network_trust_does_not_follow_forwarded_headers() {
        let network = Network::from_config(&json!({"trust_local_network":true}), &Value::Null);
        let mut headers = HeaderMap::new();
        headers.insert("host", "aac.test".parse().unwrap());
        let peer = "192.168.0.4".parse().unwrap();
        let direct = network.connection(&headers, peer, false);
        assert!(direct.secure);
        assert_eq!(direct.transport, Transport::Plain);
        headers.insert("x-forwarded-for", "127.0.0.1".parse().unwrap());
        headers.insert("x-forwarded-proto", "https".parse().unwrap());
        let forwarded = network.connection(&headers, peer, false);
        assert!(!forwarded.secure);
        assert_eq!(forwarded.client_key(), "192.168.0.4");
    }

    #[test]
    fn trusted_proxy_uses_rightmost_client_and_never_admits_plain_credentials() {
        let network = Network {
            proxy: Proxy::Lan(vec!["192.168.1.9".parse().unwrap()]),
            ..Network::default()
        };
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "127.0.0.1, 192.0.2.46".parse().unwrap());
        headers.insert("x-forwarded-proto", "https".parse().unwrap());
        let peer = "192.168.1.9".parse().unwrap();
        let connection = network.connection(&headers, peer, false);
        assert_eq!(connection.client_key(), "proxy:192.0.2.46");
        assert!(connection.secure && connection.credential_allowed(Some("loopback")));
        assert!(!connection.credential_allowed(Some("plain")));
        headers.insert("x-forwarded-proto", "https, http".parse().unwrap());
        assert!(!network.connection(&headers, peer, false).secure);
    }

    #[test]
    fn a_recorded_transport_is_a_floor_for_the_current_hop() {
        // F1: a session born on loopback or over TLS is refused from a plain hop, and a
        // session born on a plain trusted-LAN hop keeps working there.
        let network = Network::from_config(&Value::Null, &Value::Null);
        let mut headers = HeaderMap::new();
        headers.insert("host", "127.0.0.1:3000".parse().unwrap());
        let local = network.connection(&headers, "127.0.0.1".parse().unwrap(), false);
        assert_eq!(local.transport, Transport::Loopback);
        let mut lan_headers = HeaderMap::new();
        lan_headers.insert("host", "127.0.0.1:3000".parse().unwrap());
        let plain = network.connection(&lan_headers, "192.168.1.50".parse().unwrap(), false);
        assert_eq!(plain.transport, Transport::Plain);
        let tls = network.connection(&lan_headers, "192.168.1.50".parse().unwrap(), true);
        assert_eq!(tls.transport, Transport::Encrypted);

        for (recorded, expected) in [
            (None, true),
            (Some("plain"), true),
            (Some("loopback"), false),
            (Some("encrypted"), false),
        ] {
            assert_eq!(
                plain.credential_allowed(recorded),
                expected,
                "plain hop, recorded {recorded:?}"
            );
        }
        for connection in [&local, &tls] {
            for recorded in [Some("plain"), Some("loopback"), Some("encrypted")] {
                assert!(
                    connection.credential_allowed(recorded),
                    "{:?} hop, recorded {recorded:?}",
                    connection.transport
                );
            }
        }
    }

    #[test]
    fn tray_scope_does_not_expand_with_public_case_matching() {
        assert!(public(&Method::POST, "/API/AUTH/LOGIN"));
        assert!(!public(&Method::DELETE, "/api/auth/devices/pair"));
        assert!(device_scope(&Method::HEAD, "/api/auth/devices/me"));
        assert!(!device_scope(&Method::GET, "/api/Auth/devices/me"));
        assert!(!device_scope(&Method::POST, "/api/accounts/dashboard"));
    }
}
