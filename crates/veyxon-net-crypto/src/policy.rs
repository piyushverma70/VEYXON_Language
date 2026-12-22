use std::env;
use std::fmt::Write as _;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::Arc;

use crate::error::NetCryptoError;

pub const POLICY_ENV: &str = "VEYXON_NET_POLICY";
pub const ALLOW_ENV: &str = "VEYXON_NET_ALLOW";
pub const DENY_ENV: &str = "VEYXON_NET_DENY";
pub const BLOCK_PRIVATE_ENV: &str = "VEYXON_NET_BLOCK_PRIVATE";
pub const LEGACY_POLICY_ENV: &str = "VYRON_NET_POLICY";
pub const LEGACY_ALLOW_ENV: &str = "VYRON_NET_ALLOW";
pub const LEGACY_DENY_ENV: &str = "VYRON_NET_DENY";
pub const LEGACY_BLOCK_PRIVATE_ENV: &str = "VYRON_NET_BLOCK_PRIVATE";

pub(crate) type DnsLookup<'a> = dyn Fn(&str, u16) -> io::Result<Vec<SocketAddr>> + Send + Sync + 'a;

#[cfg(test)]
pub(crate) static TEST_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkOp {
    Dns,
    Http,
    Tcp,
    Udp,
}

impl NetworkOp {
    pub fn as_str(self) -> &'static str {
        match self {
            NetworkOp::Dns => "net.resolve",
            NetworkOp::Http => "http",
            NetworkOp::Tcp => "net.tcp_send",
            NetworkOp::Udp => "net.udp_send",
        }
    }

    pub fn flag_name(self) -> &'static str {
        match self {
            NetworkOp::Dns => "allow_dns",
            NetworkOp::Http => "allow_http",
            NetworkOp::Tcp => "allow_tcp",
            NetworkOp::Udp => "allow_udp",
        }
    }
}

/// CLI `--allow-net` opt-in option for standalone `.vy` scripts or narrowing manifests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliAllowNet {
    AllPublic,
    Hosts(Vec<String>),
}

/// Pure-data specification converted from `veyxon.toml` `[permissions.network]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestNetworkSpec {
    pub policy: String,
    pub allow: Vec<String>,
    pub deny: Vec<String>,
    pub allow_private: bool,
    pub allow_dns: bool,
    pub allow_http: bool,
    pub allow_tcp: bool,
    pub allow_udp: bool,
    pub allow_redirects: bool,
    pub allow_wildcards: bool,
}

impl Default for ManifestNetworkSpec {
    fn default() -> Self {
        Self {
            policy: "deny".to_string(),
            allow: Vec::new(),
            deny: Vec::new(),
            allow_private: false,
            allow_dns: false,
            allow_http: false,
            allow_tcp: false,
            allow_udp: false,
            allow_redirects: false,
            allow_wildcards: false,
        }
    }
}

pub fn validate_port(port: i32, context: &str) -> Result<u16, NetCryptoError> {
    if !(1..=65535).contains(&port) {
        return Err(NetCryptoError::new(
            "R024",
            format!(
                "Invalid network port {} in '{}': must be 1..=65535.",
                port, context
            ),
            "Provide a valid TCP/UDP port between 1 and 65535.",
        ));
    }
    Ok(port as u16)
}

pub fn validate_timeout_ms(timeout_ms: i32, context: &str) -> Result<u64, NetCryptoError> {
    if !(1..=120_000).contains(&timeout_ms) {
        return Err(NetCryptoError::new(
            "R024",
            format!(
                "Invalid timeout {} ms in '{}': must be 1..=120000.",
                timeout_ms, context
            ),
            "Use a bounded timeout between 1 ms and 120000 ms.",
        ));
    }
    Ok(timeout_ms as u64)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HostPattern {
    /// Canonical lowercase host, IPv4/IPv6 string, `*`, or suffix (after `*.`) when `wildcard_suffix` is true.
    host: String,
    port: Option<u16>,
    /// True for `*.domain` subdomain patterns (strict label-boundary match).
    wildcard_suffix: bool,
}

impl HostPattern {
    fn format_canonical(&self) -> String {
        let host_part = if self.wildcard_suffix {
            format!("*.{}", self.host)
        } else if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        match self.port {
            Some(p) => format!("{}:{}", host_part, p),
            None => host_part,
        }
    }
}

/// Immutable, pre-validated network permission policy enforced across VEYXON execution engines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkPolicy {
    base_allow: bool,
    allow: Vec<HostPattern>,
    allow_extra: Vec<Vec<HostPattern>>,
    deny: Vec<HostPattern>,
    allow_private: bool,
    allow_dns: bool,
    allow_http: bool,
    allow_tcp: bool,
    allow_udp: bool,
    allow_redirects: bool,
    allow_wildcards: bool,
    allow_any_public: bool,
}

impl NetworkPolicy {
    /// Strict fail-closed default-deny policy (no network access permitted).
    pub fn default_deny() -> Self {
        Self {
            base_allow: false,
            allow: Vec::new(),
            allow_extra: Vec::new(),
            deny: Vec::new(),
            allow_private: false,
            allow_dns: false,
            allow_http: false,
            allow_tcp: false,
            allow_udp: false,
            allow_redirects: false,
            allow_wildcards: false,
            allow_any_public: false,
        }
    }

    pub fn arc_default_deny() -> Arc<Self> {
        Arc::new(Self::default_deny())
    }

    pub fn allow_redirects(&self) -> bool {
        self.allow_redirects
    }

    pub fn allow_private(&self) -> bool {
        self.allow_private
    }

    pub fn allow_wildcards(&self) -> bool {
        self.allow_wildcards
    }

    /// Build and validate an immutable policy from a manifest `[permissions.network]` section.
    pub fn from_manifest_spec(spec: &ManifestNetworkSpec) -> Result<Self, NetCryptoError> {
        let pol = spec.policy.trim();
        let policy_allows = if pol.eq_ignore_ascii_case("deny") {
            false
        } else if pol.eq_ignore_ascii_case("allow") {
            true
        } else {
            return Err(config_error(
                format!(
                    "Invalid [permissions.network] policy '{}': expected 'allow' or 'deny'.",
                    spec.policy
                ),
                "Set policy = \"deny\" or policy = \"allow\" in [permissions.network].",
            ));
        };

        let mut allow = Vec::with_capacity(spec.allow.len());
        for entry in &spec.allow {
            allow.push(parse_pattern_strict(
                entry.trim(),
                "[permissions.network].allow",
                spec.allow_wildcards,
            )?);
        }

        let mut deny = Vec::with_capacity(spec.deny.len());
        for entry in &spec.deny {
            deny.push(parse_pattern_strict(
                entry.trim(),
                "[permissions.network].deny",
                spec.allow_wildcards,
            )?);
        }

        // Fail closed when policy = "allow" has an empty allowlist.
        let base_allow = policy_allows && !allow.is_empty();

        Ok(Self {
            base_allow,
            allow,
            allow_extra: Vec::new(),
            deny,
            allow_private: spec.allow_private,
            allow_dns: spec.allow_dns,
            allow_http: spec.allow_http,
            allow_tcp: spec.allow_tcp,
            allow_udp: spec.allow_udp,
            allow_redirects: spec.allow_redirects,
            allow_wildcards: spec.allow_wildcards,
            allow_any_public: false,
        })
    }

    /// Build an immutable policy for a standalone `.vy` program without `veyxon.toml`.
    /// Defaults strictly to deny-all unless `--allow-net` or `VEYXON_NET_ALLOW` is explicitly set.
    /// Private-IP blocking, redirects=false, and wildcards=false remain enforced.
    pub fn from_standalone(
        cli_allow: Option<&CliAllowNet>,
        env_allow_raw: Option<&str>,
    ) -> Result<Self, NetCryptoError> {
        let env_allow = match env_allow_raw {
            Some(raw) if !raw.trim().is_empty() => {
                Some(parse_list_with_wildcards(ALLOW_ENV, raw, false, true)?)
            }
            _ => None,
        };

        let has_opt_in = cli_allow.is_some() || env_allow.is_some();
        if !has_opt_in {
            return Ok(Self::default_deny());
        }

        let mut allow = Vec::new();
        let mut allow_extra = Vec::new();
        let mut allow_any_public = false;

        match cli_allow {
            Some(CliAllowNet::AllPublic) => {
                allow_any_public = true;
            }
            Some(CliAllowNet::Hosts(entries)) => {
                if entries.is_empty() {
                    return Err(config_error(
                        "Empty host list passed to '--allow-net='.",
                        "Provide comma-separated host or host:port entries, or omit '=' for '--allow-net'.",
                    ));
                }
                for entry in entries {
                    allow.push(parse_pattern_strict(entry.trim(), "--allow-net", false)?);
                }
            }
            None => {}
        }

        if let Some(env_list) = env_allow {
            if allow.is_empty() && !allow_any_public {
                allow = env_list;
            } else {
                allow_extra.push(env_list);
            }
        }

        Ok(Self {
            base_allow: allow_any_public || !allow.is_empty(),
            allow,
            allow_extra,
            deny: Vec::new(),
            allow_private: false,
            allow_dns: true,
            allow_http: true,
            allow_tcp: true,
            allow_udp: true,
            allow_redirects: false,
            allow_wildcards: false,
            allow_any_public,
        })
    }

    /// Narrow an existing manifest policy with CLI `--allow-net` (never widens).
    pub fn narrow_with_cli_allow(
        &self,
        cli_allow: Option<&CliAllowNet>,
    ) -> Result<Self, NetCryptoError> {
        let mut out = self.clone();
        if let Some(CliAllowNet::Hosts(entries)) = cli_allow {
            if entries.is_empty() {
                return Err(config_error(
                    "Empty host list passed to '--allow-net='.",
                    "Provide comma-separated host or host:port entries.",
                ));
            }
            let mut extra = Vec::with_capacity(entries.len());
            for entry in entries {
                extra.push(parse_pattern_strict(
                    entry.trim(),
                    "--allow-net",
                    self.allow_wildcards,
                )?);
            }
            out.allow_extra.push(extra);
        }
        Ok(out)
    }

    /// Intersect this policy with process `VEYXON_NET_*` environment controls using
    /// most-restrictive-wins semantics (env can only narrow, never broaden).
    pub fn intersect_env(&self) -> Result<Self, NetCryptoError> {
        let env_cfg = load_policy_config_with_wildcards(self.allow_wildcards, true)?;
        let mut out = self.clone();
        if env_cfg.deny_all {
            out.base_allow = false;
        }
        if env_cfg.block_private {
            out.allow_private = false;
        }
        if !env_cfg.deny.is_empty() {
            out.deny.extend(env_cfg.deny);
        }
        if !env_cfg.allow.is_empty() {
            out.allow_extra.push(env_cfg.allow);
        }
        Ok(out)
    }

    /// Canonical wire representation embedded in compiled native binaries.
    pub fn encode_wire(&self) -> String {
        let mut out = String::from("VEYXON_NET_POLICY_V1\n");
        let _ = writeln!(
            out,
            "policy={}",
            if self.base_allow { "allow" } else { "deny" }
        );
        let _ = writeln!(out, "allow_private={}", u8::from(self.allow_private));
        let _ = writeln!(out, "allow_dns={}", u8::from(self.allow_dns));
        let _ = writeln!(out, "allow_http={}", u8::from(self.allow_http));
        let _ = writeln!(out, "allow_tcp={}", u8::from(self.allow_tcp));
        let _ = writeln!(out, "allow_udp={}", u8::from(self.allow_udp));
        let _ = writeln!(out, "allow_redirects={}", u8::from(self.allow_redirects));
        let _ = writeln!(out, "allow_wildcards={}", u8::from(self.allow_wildcards));
        let _ = writeln!(out, "allow_any_public={}", u8::from(self.allow_any_public));
        let allow_str: Vec<String> = self
            .allow
            .iter()
            .map(HostPattern::format_canonical)
            .collect();
        let _ = writeln!(out, "allow={}", allow_str.join(","));
        let deny_str: Vec<String> = self
            .deny
            .iter()
            .map(HostPattern::format_canonical)
            .collect();
        let _ = writeln!(out, "deny={}", deny_str.join(","));
        for extra in &self.allow_extra {
            let s: Vec<String> = extra.iter().map(HostPattern::format_canonical).collect();
            let _ = writeln!(out, "allow_extra={}", s.join(","));
        }
        out
    }

    /// Decode and strictly validate an embedded wire policy (fails closed on any anomaly).
    pub fn decode_wire(raw: &str) -> Result<Self, NetCryptoError> {
        let mut lines = raw.lines();
        let Some(header) = lines.next() else {
            return Err(config_error(
                "Empty embedded network policy.",
                "Rebuild the executable with 'veyxon build'.",
            ));
        };
        if header != "VEYXON_NET_POLICY_V1" && header != "VYRON_NET_POLICY_V1" {
            return Err(config_error(
                "Invalid embedded network policy header.",
                "Rebuild the executable with 'veyxon build'.",
            ));
        }

        let mut base_allow: Option<bool> = None;
        let mut allow_private: Option<bool> = None;
        let mut allow_dns: Option<bool> = None;
        let mut allow_http: Option<bool> = None;
        let mut allow_tcp: Option<bool> = None;
        let mut allow_udp: Option<bool> = None;
        let mut allow_redirects: Option<bool> = None;
        let mut allow_wildcards: Option<bool> = None;
        let mut allow_any_public: Option<bool> = None;
        let mut allow_raw: Option<String> = None;
        let mut deny_raw: Option<String> = None;
        let mut allow_extra_raw: Vec<String> = Vec::new();

        for line in lines {
            if line.is_empty() {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                return Err(config_error(
                    "Malformed line in embedded network policy.",
                    "Rebuild the executable with 'veyxon build'.",
                ));
            };
            match k {
                "policy" => {
                    if base_allow.is_some() {
                        return Err(config_error(
                            "Duplicate 'policy' in embedded network policy.",
                            "Rebuild the executable.",
                        ));
                    }
                    base_allow = Some(match v {
                        "allow" => true,
                        "deny" => false,
                        _ => {
                            return Err(config_error(
                                "Invalid 'policy' in embedded network policy.",
                                "Rebuild the executable.",
                            ))
                        }
                    });
                }
                "allow_private" => assign_wire_bool(&mut allow_private, v, k)?,
                "allow_dns" => assign_wire_bool(&mut allow_dns, v, k)?,
                "allow_http" => assign_wire_bool(&mut allow_http, v, k)?,
                "allow_tcp" => assign_wire_bool(&mut allow_tcp, v, k)?,
                "allow_udp" => assign_wire_bool(&mut allow_udp, v, k)?,
                "allow_redirects" => assign_wire_bool(&mut allow_redirects, v, k)?,
                "allow_wildcards" => assign_wire_bool(&mut allow_wildcards, v, k)?,
                "allow_any_public" => assign_wire_bool(&mut allow_any_public, v, k)?,
                "allow" => {
                    if allow_raw.is_some() {
                        return Err(config_error(
                            "Duplicate 'allow' in embedded network policy.",
                            "Rebuild the executable.",
                        ));
                    }
                    allow_raw = Some(v.to_string());
                }
                "deny" => {
                    if deny_raw.is_some() {
                        return Err(config_error(
                            "Duplicate 'deny' in embedded network policy.",
                            "Rebuild the executable.",
                        ));
                    }
                    deny_raw = Some(v.to_string());
                }
                "allow_extra" => allow_extra_raw.push(v.to_string()),
                _ => {
                    return Err(config_error(
                        format!("Unknown key '{}' in embedded network policy.", k),
                        "Rebuild the executable with 'veyxon build'.",
                    ));
                }
            }
        }

        let allow_wildcards = allow_wildcards.ok_or_else(|| {
            config_error("Missing 'allow_wildcards' in embedded policy.", "Rebuild.")
        })?;
        let allow_any_public = allow_any_public.ok_or_else(|| {
            config_error("Missing 'allow_any_public' in embedded policy.", "Rebuild.")
        })?;
        let allow = match allow_raw.as_deref() {
            Some("") => Vec::new(),
            Some(s) => {
                parse_list_with_wildcards("embedded allow", s, allow_wildcards, allow_any_public)?
            }
            None => {
                return Err(config_error(
                    "Missing 'allow' in embedded policy.",
                    "Rebuild.",
                ))
            }
        };
        let deny = match deny_raw.as_deref() {
            Some("") => Vec::new(),
            Some(s) => {
                parse_list_with_wildcards("embedded deny", s, allow_wildcards, allow_any_public)?
            }
            None => {
                return Err(config_error(
                    "Missing 'deny' in embedded policy.",
                    "Rebuild.",
                ))
            }
        };
        let mut allow_extra = Vec::with_capacity(allow_extra_raw.len());
        for raw_ex in allow_extra_raw {
            if !raw_ex.is_empty() {
                allow_extra.push(parse_list_with_wildcards(
                    "embedded allow_extra",
                    &raw_ex,
                    allow_wildcards,
                    true,
                )?);
            }
        }

        let base = base_allow
            .ok_or_else(|| config_error("Missing 'policy' in embedded policy.", "Rebuild."))?;
        Ok(Self {
            base_allow: base && (allow_any_public || !allow.is_empty()),
            allow,
            allow_extra,
            deny,
            allow_private: allow_private.ok_or_else(|| {
                config_error("Missing 'allow_private' in embedded policy.", "Rebuild.")
            })?,
            allow_dns: allow_dns.ok_or_else(|| {
                config_error("Missing 'allow_dns' in embedded policy.", "Rebuild.")
            })?,
            allow_http: allow_http.ok_or_else(|| {
                config_error("Missing 'allow_http' in embedded policy.", "Rebuild.")
            })?,
            allow_tcp: allow_tcp.ok_or_else(|| {
                config_error("Missing 'allow_tcp' in embedded policy.", "Rebuild.")
            })?,
            allow_udp: allow_udp.ok_or_else(|| {
                config_error("Missing 'allow_udp' in embedded policy.", "Rebuild.")
            })?,
            allow_redirects: allow_redirects.ok_or_else(|| {
                config_error("Missing 'allow_redirects' in embedded policy.", "Rebuild.")
            })?,
            allow_wildcards,
            allow_any_public,
        })
    }

    pub fn check_operation(&self, op: NetworkOp) -> Result<(), NetCryptoError> {
        if !self.base_allow {
            return Err(config_error(
                format!("Network access ('{}') is denied by network policy.", op.as_str()),
                "Grant network permissions in veyxon.toml [permissions.network] or pass '--allow-net' / VEYXON_NET_ALLOW for standalone scripts.",
            ));
        }
        let op_allowed = match op {
            NetworkOp::Dns => self.allow_dns,
            NetworkOp::Http => self.allow_http,
            NetworkOp::Tcp => self.allow_tcp,
            NetworkOp::Udp => self.allow_udp,
        };
        if !op_allowed {
            return Err(config_error(
                format!(
                    "Network operation '{}' is disabled by policy ('{} = false').",
                    op.as_str(),
                    op.flag_name()
                ),
                format!(
                    "Set '{} = true' in [permissions.network] if this operation is required.",
                    op.flag_name()
                ),
            ));
        }
        Ok(())
    }

    pub fn check_host(
        &self,
        op: NetworkOp,
        host: &str,
        port: Option<u16>,
    ) -> Result<(), NetCryptoError> {
        let host_clean = normalize_and_validate_target_host(host)?;
        self.check_operation(op)?;

        if let Some(rule) = self.deny.iter().find(|r| r.matches(&host_clean, port)) {
            return Err(config_error(
                format!(
                    "Network access to '{}' is blocked by deny rule ('{}').",
                    destination_label(&host_clean, port),
                    rule.format_canonical()
                ),
                "Remove the deny rule or connect to a permitted destination.",
            ));
        }

        if !self.allow_private {
            if let Ok(ip) = host_clean.parse::<IpAddr>() {
                if is_restricted_ip(ip) {
                    return Err(config_error(
                        format!(
                            "Private/restricted IP '{}' is blocked by network policy (allow_private = false).",
                            ip
                        ),
                        "Private and loopback destinations require explicit allow_private = true in [permissions.network].",
                    ));
                }
            }
        }

        if !self.allow_any_public {
            if self.allow.is_empty() || !self.allow.iter().any(|r| r.matches(&host_clean, port)) {
                let hint = if port.is_none() {
                    "Add a host-only entry (e.g. 'api.example.com') to [permissions.network].allow to permit DNS resolution."
                } else {
                    "Add the destination host or host:port to [permissions.network].allow or --allow-net."
                };
                return Err(config_error(
                    format!(
                        "Network access to '{}' is not permitted by allowlist.",
                        destination_label(&host_clean, port)
                    ),
                    hint,
                ));
            }
        }

        for extra in &self.allow_extra {
            if !extra.iter().any(|r| r.matches(&host_clean, port)) {
                return Err(config_error(
                    format!(
                        "Network access to '{}' is not permitted by intersecting allowlist.",
                        destination_label(&host_clean, port)
                    ),
                    "Ensure the destination satisfies both manifest and environment/CLI allowlists.",
                ));
            }
        }

        Ok(())
    }

    pub fn validate_resolved(
        &self,
        host: &str,
        addrs: &[SocketAddr],
    ) -> Result<(), NetCryptoError> {
        if addrs.is_empty() {
            return Err(NetCryptoError::new(
                "R025",
                format!("DNS resolution returned no addresses for '{}'.", host),
                "Check that the hostname resolves to an IPv4 or IPv6 address.",
            ));
        }
        for addr in addrs {
            let ip = addr.ip();
            let ip_str = ip.to_string();
            if let Some(rule) = self.deny.iter().find(|r| {
                r.port
                    .map_or(true, |p| p == addr.port() || addr.port() == 0)
                    && host_matches_pattern(r, &ip_str)
            }) {
                return Err(config_error(
                    format!(
                        "Resolved IP '{}' for '{}' is blocked by deny rule ('{}').",
                        ip,
                        host,
                        rule.format_canonical()
                    ),
                    "Resolved IP addresses matching deny rules are rejected.",
                ));
            }
            if !self.allow_private && is_restricted_ip(ip) {
                return Err(config_error(
                    format!(
                        "Resolved IP '{}' for '{}' is blocked by network policy (allow_private = false).",
                        ip, host
                    ),
                    "Only public IP destinations are allowed unless allow_private = true is explicitly granted.",
                ));
            }
        }
        Ok(())
    }

    pub fn resolve_and_validate_with_lookup(
        &self,
        op: NetworkOp,
        host: &str,
        port: u16,
        lookup: &DnsLookup<'_>,
    ) -> Result<Vec<SocketAddr>, NetCryptoError> {
        let host_clean = normalize_and_validate_target_host(host)?;
        self.check_host(op, &host_clean, Some(port))?;
        let raw = lookup(&host_clean, port).map_err(|e| {
            NetCryptoError::new(
                "R025",
                format!("DNS resolution failed for '{}:{}': {}", host_clean, port, e),
                "Verify the hostname, port, and network connectivity.",
            )
        })?;
        let addrs: Vec<SocketAddr> = raw
            .into_iter()
            .map(|a| SocketAddr::new(a.ip(), port))
            .collect();
        self.validate_resolved(&host_clean, &addrs)?;
        Ok(addrs)
    }

    pub fn resolve_and_validate(
        &self,
        op: NetworkOp,
        host: &str,
        port: u16,
    ) -> Result<Vec<SocketAddr>, NetCryptoError> {
        self.resolve_and_validate_with_lookup(op, host, port, &default_lookup)
    }

    pub fn resolve_host_ips_with_lookup(
        &self,
        host: &str,
        lookup: &DnsLookup<'_>,
    ) -> Result<Vec<IpAddr>, NetCryptoError> {
        let host_clean = normalize_and_validate_target_host(host)?;
        self.check_host(NetworkOp::Dns, &host_clean, None)?;
        let raw = lookup(&host_clean, 0).map_err(|e| {
            NetCryptoError::new(
                "R025",
                format!("DNS resolution failed for '{}': {}", host_clean, e),
                "Verify the hostname and network connectivity.",
            )
        })?;
        let addrs: Vec<SocketAddr> = raw
            .into_iter()
            .map(|a| SocketAddr::new(a.ip(), 0))
            .collect();
        self.validate_resolved(&host_clean, &addrs)?;
        let mut ips = Vec::with_capacity(addrs.len());
        for addr in addrs {
            if !ips.contains(&addr.ip()) {
                ips.push(addr.ip());
            }
        }
        Ok(ips)
    }

    pub fn resolve_host_ips(&self, host: &str) -> Result<Vec<IpAddr>, NetCryptoError> {
        self.resolve_host_ips_with_lookup(host, &default_lookup)
    }
}

fn assign_wire_bool(slot: &mut Option<bool>, val: &str, key: &str) -> Result<(), NetCryptoError> {
    if slot.is_some() {
        return Err(config_error(
            format!("Duplicate '{}' in embedded network policy.", key),
            "Rebuild the executable with 'veyxon build'.",
        ));
    }
    *slot = Some(match val {
        "1" => true,
        "0" => false,
        _ => {
            return Err(config_error(
                format!(
                    "Invalid boolean '{}' for '{}' in embedded network policy.",
                    val, key
                ),
                "Rebuild the executable with 'veyxon build'.",
            ))
        }
    });
    Ok(())
}

struct PolicyConfig {
    deny_all: bool,
    allow: Vec<HostPattern>,
    deny: Vec<HostPattern>,
    block_private: bool,
}

fn config_error(message: impl Into<String>, hint: impl Into<String>) -> NetCryptoError {
    NetCryptoError::new("R024", message, hint)
}

fn env_opt(name: &str) -> Result<Option<String>, NetCryptoError> {
    match env::var(name) {
        Ok(v) => Ok(Some(v)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => Err(config_error(
            format!(
                "Network policy environment variable {} is not valid UTF-8.",
                name
            ),
            "Set network policy variables to ASCII host/port patterns.",
        )),
    }
}

fn env_opt_with_legacy(primary: &str, legacy: &str) -> Result<Option<String>, NetCryptoError> {
    if let Some(v) = env_opt(primary)? {
        return Ok(Some(v));
    }
    if let Some(v) = env_opt(legacy)? {
        eprintln!(
            "warning: environment variable '{}' is deprecated; use '{}' instead.",
            legacy, primary
        );
        return Ok(Some(v));
    }
    Ok(None)
}

fn parse_port(raw: &str, var_name: &str) -> Result<u16, NetCryptoError> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(config_error(
            format!(
                "Invalid port '{}' in {} entry. Use 'host', 'host:port', or '*'.",
                raw, var_name
            ),
            "Use a numeric port between 1 and 65535, or omit the port for a host-only rule.",
        ));
    }
    let port = raw.parse::<u16>().map_err(|_| {
        config_error(
            format!(
                "Invalid port '{}' in {} entry. Use a numeric port between 1 and 65535.",
                raw, var_name
            ),
            "Use a numeric port between 1 and 65535.",
        )
    })?;
    if port == 0 {
        return Err(config_error(
            format!("Invalid port 0 in {} entry.", var_name),
            "Use a numeric port between 1 and 65535.",
        ));
    }
    Ok(port)
}

fn validate_dns_labels(host: &str, var_name: &str) -> Result<(), NetCryptoError> {
    if host.is_empty()
        || host.len() > 253
        || host.contains('*')
        || host.starts_with('.')
        || host.ends_with('.')
        || host
            .bytes()
            .any(|b| !(b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.'))
    {
        return Err(config_error(
            format!("Invalid host pattern '{}' in {}.", host, var_name),
            "Use a valid ASCII hostname (letters, digits, '-', '_', '.') or an IP address without trailing dots.",
        ));
    }
    let mut last_label = "";
    for label in host.split('.') {
        if label.is_empty() || label.len() > 63 || label.starts_with('-') || label.ends_with('-') {
            return Err(config_error(
                format!("Invalid host pattern '{}' in {}.", host, var_name),
                "Use a valid hostname or IP address without empty labels.",
            ));
        }
        last_label = label;
    }
    // Reject non-canonical numeric/hex shorthand IPv4 obfuscations like 127.1 or 2130706433.
    if last_label.bytes().all(|b| b.is_ascii_digit())
        || (last_label.starts_with("0x") || last_label.starts_with("0X"))
            && last_label.len() > 2
            && last_label[2..].bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(config_error(
            format!(
                "Invalid non-canonical numeric host '{}' in {}.",
                host, var_name
            ),
            "Use a standard dotted-quad IPv4 address (e.g. 93.184.216.34) or DNS hostname.",
        ));
    }
    Ok(())
}

fn parse_host_token_with_wildcards(
    host: &str,
    var_name: &str,
    allow_wildcards: bool,
    allow_bare_star: bool,
) -> Result<(String, bool), NetCryptoError> {
    if host == "*" {
        if allow_wildcards || allow_bare_star {
            return Ok(("*".to_string(), false));
        }
        return Err(config_error(
            format!(
                "Invalid wildcard host '*' in {} (wildcards are disabled).",
                var_name
            ),
            "List explicit hostnames/IPs or set allow_wildcards = true in [permissions.network].",
        ));
    }
    if let Some(suffix) = host.strip_prefix("*.") {
        if !allow_wildcards {
            return Err(config_error(
                format!("Invalid wildcard host pattern '{}' in {} (wildcards are disabled).", host, var_name),
                "Set allow_wildcards = true in [permissions.network] to enable subdomain wildcards.",
            ));
        }
        if suffix.parse::<IpAddr>().is_ok() {
            return Err(config_error(
                format!("Invalid wildcard IP pattern '{}' in {}.", host, var_name),
                "Wildcard patterns apply only to DNS domain suffixes (e.g. '*.example.com').",
            ));
        }
        validate_dns_labels(suffix, var_name)?;
        return Ok((suffix.to_ascii_lowercase(), true));
    }
    if host.contains('*') {
        return Err(config_error(
            format!("Invalid wildcard host pattern '{}' in {}.", host, var_name),
            "Only exact '*.domain' subdomain patterns are allowed when allow_wildcards = true.",
        ));
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok((ip.to_string(), false));
    }
    validate_dns_labels(host, var_name)?;
    Ok((host.to_ascii_lowercase(), false))
}

fn parse_pattern_impl(
    raw: &str,
    var_name: &str,
    allow_wildcards: bool,
    allow_bare_star: bool,
) -> Result<HostPattern, NetCryptoError> {
    if raw.is_empty()
        || raw.chars().any(|c| c.is_whitespace() || c == '\0')
        || raw.contains('/')
        || raw.contains('@')
        || raw.contains('\\')
    {
        return Err(config_error(
            format!("Malformed {} entry '{}'.", var_name, raw),
            "Use entries of the form 'host', 'host:port', '[IPv6]', or '[IPv6]:port'.",
        ));
    }

    let (host, wildcard_suffix, port) = if let Some(rest) = raw.strip_prefix('[') {
        let end = rest.find(']').ok_or_else(|| {
            config_error(
                format!("Malformed IPv6 entry '{}' in {}.", raw, var_name),
                "Close the '[' bracket around IPv6 addresses, e.g. '[::1]:443'.",
            )
        })?;
        let host = &rest[..end];
        let after = &rest[end + 1..];
        let ip = host.parse::<Ipv6Addr>().map_err(|_| {
            config_error(
                format!("Invalid bracketed IPv6 address '{}' in {}.", raw, var_name),
                "Use a valid IPv6 literal such as '[::1]' or '[::1]:443'.",
            )
        })?;
        if after.is_empty() {
            (ip.to_string(), false, None)
        } else if let Some(p) = after.strip_prefix(':') {
            (ip.to_string(), false, Some(parse_port(p, var_name)?))
        } else {
            return Err(config_error(
                format!("Malformed bracketed entry '{}' in {}.", raw, var_name),
                "Use '[IPv6]' or '[IPv6]:port'.",
            ));
        }
    } else if raw.matches(':').count() == 1 {
        let (h, p) = raw.split_once(':').expect("one colon exists");
        let (canon, wc) =
            parse_host_token_with_wildcards(h, var_name, allow_wildcards, allow_bare_star)?;
        (canon, wc, Some(parse_port(p, var_name)?))
    } else if raw.contains(':') {
        let ip = raw.parse::<Ipv6Addr>().map_err(|_| {
            config_error(
                format!("Invalid IPv6 entry '{}' in {}.", raw, var_name),
                "Use a valid IPv6 literal, e.g. '::1' or '[::1]:443'.",
            )
        })?;
        (ip.to_string(), false, None)
    } else {
        let (canon, wc) =
            parse_host_token_with_wildcards(raw, var_name, allow_wildcards, allow_bare_star)?;
        (canon, wc, None)
    };

    Ok(HostPattern {
        host,
        port,
        wildcard_suffix,
    })
}

fn parse_pattern_strict(
    raw: &str,
    var_name: &str,
    allow_wildcards: bool,
) -> Result<HostPattern, NetCryptoError> {
    parse_pattern_impl(raw, var_name, allow_wildcards, allow_wildcards)
}

fn parse_list_with_wildcards(
    var_name: &str,
    raw: &str,
    allow_wildcards: bool,
    allow_bare_star: bool,
) -> Result<Vec<HostPattern>, NetCryptoError> {
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in raw.split(',') {
        let entry = entry.trim();
        if entry.is_empty() {
            return Err(config_error(
                format!("Malformed {} list: empty entry.", var_name),
                "Remove trailing or repeated commas from the comma-separated list.",
            ));
        }
        out.push(parse_pattern_impl(
            entry,
            var_name,
            allow_wildcards,
            allow_bare_star,
        )?);
    }
    Ok(out)
}

fn load_policy_config_with_wildcards(
    allow_wildcards: bool,
    allow_bare_star: bool,
) -> Result<PolicyConfig, NetCryptoError> {
    let mut deny_all = false;
    if let Some(raw) = env_opt_with_legacy(POLICY_ENV, LEGACY_POLICY_ENV)? {
        let value = raw.trim();
        if value.is_empty() || value.eq_ignore_ascii_case("allow") {
            deny_all = false;
        } else if value.eq_ignore_ascii_case("deny") {
            deny_all = true;
        } else {
            return Err(config_error(
                format!(
                    "Invalid {} value '{}': expected 'allow' or 'deny'.",
                    POLICY_ENV, raw
                ),
                "Set VEYXON_NET_POLICY=deny or VEYXON_NET_POLICY=allow (or unset it).",
            ));
        }
    }

    let allow = match env_opt_with_legacy(ALLOW_ENV, LEGACY_ALLOW_ENV)? {
        Some(raw) => parse_list_with_wildcards(ALLOW_ENV, &raw, allow_wildcards, allow_bare_star)?,
        None => Vec::new(),
    };
    let deny = match env_opt_with_legacy(DENY_ENV, LEGACY_DENY_ENV)? {
        Some(raw) => parse_list_with_wildcards(DENY_ENV, &raw, allow_wildcards, allow_bare_star)?,
        None => Vec::new(),
    };

    let block_private = match env_opt_with_legacy(BLOCK_PRIVATE_ENV, LEGACY_BLOCK_PRIVATE_ENV)? {
        None => false,
        Some(raw) => {
            let value = raw.trim();
            if value.is_empty() || value == "0" || value.eq_ignore_ascii_case("false") {
                false
            } else if value == "1" || value.eq_ignore_ascii_case("true") {
                true
            } else {
                return Err(config_error(
                    format!(
                        "Invalid {} value '{}': expected '1' or '0'.",
                        BLOCK_PRIVATE_ENV, raw
                    ),
                    "Set VEYXON_NET_BLOCK_PRIVATE=1 to block non-public IP destinations, or unset it.",
                ));
            }
        }
    };

    Ok(PolicyConfig {
        deny_all,
        allow,
        deny,
        block_private,
    })
}

fn load_policy_config() -> Result<PolicyConfig, NetCryptoError> {
    load_policy_config_with_wildcards(false, true)
}

fn normalize_and_validate_target_host(host: &str) -> Result<String, NetCryptoError> {
    let trimmed = host.trim();
    if trimmed.is_empty()
        || trimmed.chars().any(|c| c.is_whitespace() || c == '\0')
        || trimmed.contains('/')
        || trimmed.contains('@')
        || trimmed.contains('\\')
        || trimmed.contains('?')
        || trimmed.contains('#')
    {
        return Err(config_error(
            format!("Invalid network target host '{}'.", host),
            "Provide a valid ASCII hostname or IP address.",
        ));
    }
    let clean = if trimmed.starts_with('[') || trimmed.ends_with(']') {
        let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
            return Err(config_error(
                format!("Malformed bracketed host '{}'.", host),
                "Use '[IPv6]' for bracketed IPv6 literals.",
            ));
        };
        let ip = inner.parse::<Ipv6Addr>().map_err(|_| {
            config_error(
                format!("Invalid bracketed IPv6 host '{}'.", host),
                "Provide a valid IPv6 literal.",
            )
        })?;
        return Ok(ip.to_string());
    } else {
        trimmed
    };
    if let Ok(ip) = clean.parse::<IpAddr>() {
        return Ok(ip.to_string());
    }
    validate_dns_labels(clean, "target host")?;
    Ok(clean.to_ascii_lowercase())
}

fn normalize_host(host: &str) -> String {
    host.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string()
}

fn host_matches_pattern(pat: &HostPattern, host: &str) -> bool {
    if pat.wildcard_suffix {
        // Strict DNS label-boundary matching: *.example.com matches a.example.com
        // and a.b.example.com, never example.com, evil-example.com, or IP literals.
        if host.parse::<IpAddr>().is_ok() {
            return false;
        }
        let suffix = &pat.host;
        if host.len() <= suffix.len() + 1 {
            return false;
        }
        let boundary = host.len() - suffix.len() - 1;
        return host.as_bytes()[boundary] == b'.'
            && host[boundary + 1..].eq_ignore_ascii_case(suffix);
    }
    if pat.host == "*" {
        return true;
    }
    if let (Ok(pat_ip), Ok(host_ip)) = (pat.host.parse::<IpAddr>(), host.parse::<IpAddr>()) {
        return pat_ip == host_ip;
    }
    pat.host.eq_ignore_ascii_case(host)
}

impl HostPattern {
    fn matches(&self, host: &str, port: Option<u16>) -> bool {
        let port_matches = match self.port {
            Some(required) => port == Some(required),
            None => true,
        };
        port_matches && host_matches_pattern(self, host)
    }
}

fn destination_label(host: &str, port: Option<u16>) -> String {
    match port {
        Some(p) => format!("{}:{}", host, p),
        None => format!("{} (DNS resolution)", host),
    }
}

/// Check hostname/port policy. `port == None` is a port-independent DNS
/// resolution check: host-only allow rules match, port-specific allow rules do
/// not, and deny rules always take precedence over allow rules.
pub fn check_host_policy(host: &str, port: Option<u16>) -> Result<(), NetCryptoError> {
    let host_clean = normalize_host(host);
    if host_clean.is_empty() {
        return Err(config_error(
            "Network host cannot be empty.",
            "Provide a valid hostname or IP address.",
        ));
    }
    let cfg = load_policy_config()?;

    if cfg.deny_all {
        return Err(config_error(
            format!(
                "Network access to '{}' is denied by VEYXON_NET_POLICY=deny.",
                destination_label(&host_clean, port)
            ),
            "Enable network capability policy or unset VEYXON_NET_POLICY=deny.",
        ));
    }

    if let Some(rule) = cfg.deny.iter().find(|rule| rule.matches(&host_clean, port)) {
        let rendered = match rule.port {
            Some(p) => format!("{}:{}", rule.host, p),
            None => rule.host.clone(),
        };
        return Err(config_error(
            format!(
                "Network access to '{}' is blocked by VEYXON_NET_DENY ('{}').",
                destination_label(&host_clean, port),
                rendered
            ),
            "Remove the block rule or connect to an allowed destination.",
        ));
    }

    if !cfg.allow.is_empty() && !cfg.allow.iter().any(|rule| rule.matches(&host_clean, port)) {
        let hint = if port.is_none() {
            "Add a host-only entry (for example 'example.com' or '*') to VEYXON_NET_ALLOW to permit DNS resolution."
        } else {
            "Add the host or host:port to VEYXON_NET_ALLOW."
        };
        return Err(config_error(
            format!(
                "Network access to '{}' is not in VEYXON_NET_ALLOW.",
                destination_label(&host_clean, port)
            ),
            hint,
        ));
    }

    Ok(())
}

fn default_lookup(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
    (host, port).to_socket_addrs().map(|iter| iter.collect())
}

fn validate_resolved_addrs(
    host: &str,
    addrs: &mut [SocketAddr],
    block_private: bool,
) -> Result<(), NetCryptoError> {
    if addrs.is_empty() {
        return Err(NetCryptoError::new(
            "R025",
            format!("DNS resolution returned no addresses for '{}'.", host),
            "Check that the hostname resolves to an IPv4 or IPv6 address.",
        ));
    }
    if block_private {
        for addr in addrs.iter() {
            if is_restricted_ip(addr.ip()) {
                return Err(NetCryptoError::new(
                    "R024",
                    format!(
                        "Resolved IP '{}' for '{}' is blocked by VEYXON_NET_BLOCK_PRIVATE.",
                        addr.ip(),
                        host
                    ),
                    "Only public IP destinations are allowed when private IP blocking is active.",
                ));
            }
        }
    }
    Ok(())
}

pub(crate) fn resolve_and_validate_with_lookup(
    host: &str,
    port: u16,
    lookup: &DnsLookup<'_>,
) -> Result<Vec<SocketAddr>, NetCryptoError> {
    let host_clean = normalize_host(host);
    check_host_policy(&host_clean, Some(port))?;
    let block_private = load_policy_config()?.block_private;
    let raw = lookup(&host_clean, port).map_err(|e| {
        NetCryptoError::new(
            "R025",
            format!("DNS resolution failed for '{}:{}': {}", host_clean, port, e),
            "Verify the hostname, port, and network connectivity.",
        )
    })?;
    let mut addrs: Vec<SocketAddr> = raw
        .into_iter()
        .map(|a| SocketAddr::new(a.ip(), port))
        .collect();
    validate_resolved_addrs(&host_clean, &mut addrs, block_private)?;
    Ok(addrs)
}

pub fn resolve_and_validate(host: &str, port: u16) -> Result<Vec<SocketAddr>, NetCryptoError> {
    resolve_and_validate_with_lookup(host, port, &default_lookup)
}

/// Resolve a host for `net.resolve` using a port-independent policy check.
pub fn resolve_host_ips(host: &str) -> Result<Vec<IpAddr>, NetCryptoError> {
    let host_clean = normalize_host(host);
    check_host_policy(&host_clean, None)?;
    let block_private = load_policy_config()?.block_private;
    let raw = default_lookup(&host_clean, 0).map_err(|e| {
        NetCryptoError::new(
            "R025",
            format!("DNS resolution failed for '{}': {}", host_clean, e),
            "Verify the hostname and network connectivity.",
        )
    })?;
    let mut addrs: Vec<SocketAddr> = raw
        .into_iter()
        .map(|a| SocketAddr::new(a.ip(), 0))
        .collect();
    validate_resolved_addrs(&host_clean, &mut addrs, block_private)?;
    let mut ips = Vec::with_capacity(addrs.len());
    for addr in addrs {
        if !ips.contains(&addr.ip()) {
            ips.push(addr.ip());
        }
    }
    Ok(ips)
}

/// Restricted/special-purpose IP classifier used by `VEYXON_NET_BLOCK_PRIVATE=1`.
///
/// IPv4 blocked ranges: 0.0.0.0/8, 10.0.0.0/8, 100.64.0.0/10, 127.0.0.0/8,
/// 169.254.0.0/16, 172.16.0.0/12, 192.0.0.0/24, 192.0.2.0/24, 192.88.99.0/24,
/// 192.168.0.0/16, 198.18.0.0/15, 198.51.100.0/24, 203.0.113.0/24,
/// 224.0.0.0/4, and 240.0.0.0/4 (including 255.255.255.255).
///
/// IPv6 blocked ranges: ::/96 (including :: and ::1, with IPv4-compatible
/// addresses classified by embedded IPv4), ::ffff:0:0/96 (IPv4-mapped,
/// classified by embedded IPv4), 64:ff9b::/96 and 64:ff9b:1::/48 (NAT64),
/// 100::/64, 2001::/32 (Teredo), 2001:2::/48, 2001:10::/28, 2001:20::/28,
/// 2001:db8::/32, 2002::/16 (6to4), fc00::/7, fe80::/10, fec0::/10, and ff00::/8.
pub fn is_restricted_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_restricted_ipv4(v4),
        IpAddr::V6(v6) => is_restricted_ipv6(v6),
    }
}

fn is_restricted_ipv4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_multicast()
        || v4.is_broadcast()
        || o[0] == 0
        || (o[0] == 100 && (64..=127).contains(&o[1]))
        || (o[0] == 192 && o[1] == 0 && matches!(o[2], 0 | 2))
        || (o[0] == 192 && o[1] == 88 && o[2] == 99)
        || (o[0] == 198 && matches!(o[1], 18 | 19))
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)
        || o[0] >= 240
}

fn is_restricted_ipv6(v6: Ipv6Addr) -> bool {
    if let Some(v4) = v6.to_ipv4_mapped() {
        return is_restricted_ipv4(v4);
    }
    if let Some(v4) = v6.to_ipv4() {
        return is_restricted_ipv4(v4);
    }
    let s = v6.segments();
    v6.is_loopback()
        || v6.is_unspecified()
        || v6.is_unique_local()
        || v6.is_unicast_link_local()
        || v6.is_multicast()
        || (s[0] == 0x0064 && s[1] == 0xff9b)
        || (s[0] == 0x0100 && s[1] == 0 && s[2] == 0 && s[3] == 0)
        || (s[0] == 0x2001 && s[1] == 0)
        || (s[0] == 0x2001 && s[1] == 0x0002 && s[2] == 0)
        || (s[0] == 0x2001 && (s[1] & 0xfff0) == 0x0010)
        || (s[0] == 0x2001 && (s[1] & 0xfff0) == 0x0020)
        || (s[0] == 0x2001 && s[1] == 0x0db8)
        || s[0] == 0x2002
        || (s[0] & 0xffc0) == 0xfec0
}

pub fn block_private_enabled() -> Result<bool, NetCryptoError> {
    Ok(load_policy_config()?.block_private)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    fn clean_env() {
        for var in [
            POLICY_ENV,
            ALLOW_ENV,
            DENY_ENV,
            BLOCK_PRIVATE_ENV,
            LEGACY_POLICY_ENV,
            LEGACY_ALLOW_ENV,
            LEGACY_DENY_ENV,
            LEGACY_BLOCK_PRIVATE_ENV,
        ] {
            env::remove_var(var);
        }
    }

    struct EnvGuard;
    impl Drop for EnvGuard {
        fn drop(&mut self) {
            clean_env();
        }
    }

    fn with_env<T>(vars: &[(&str, &str)], f: impl FnOnce() -> T) -> T {
        let _guard = TEST_ENV_LOCK.lock().unwrap();
        clean_env();
        for (k, v) in vars {
            env::set_var(k, v);
        }
        let _cleanup = EnvGuard;
        f()
    }

    #[test]
    fn restricted_ipv4_ranges_and_boundaries() {
        let blocked = [
            "0.0.0.0",
            "0.255.255.255",
            "10.0.0.0",
            "10.255.255.255",
            "100.64.0.0",
            "100.127.255.255",
            "127.0.0.0",
            "127.255.255.255",
            "169.254.0.0",
            "169.254.169.254",
            "172.16.0.0",
            "172.31.255.255",
            "192.0.0.0",
            "192.0.2.0",
            "192.0.2.255",
            "192.88.99.0",
            "192.168.0.0",
            "192.168.255.255",
            "198.18.0.0",
            "198.19.255.255",
            "198.51.100.0",
            "203.0.113.0",
            "224.0.0.0",
            "239.255.255.255",
            "240.0.0.0",
            "255.255.255.255",
        ];
        for ip in blocked {
            assert!(
                is_restricted_ip(ip.parse().unwrap()),
                "{} should be restricted",
                ip
            );
        }
        let allowed = [
            "1.1.1.1",
            "8.8.8.8",
            "9.255.255.255",
            "11.0.0.0",
            "100.63.255.255",
            "100.128.0.0",
            "126.255.255.255",
            "128.0.0.0",
            "169.253.255.255",
            "169.255.0.0",
            "172.15.255.255",
            "172.32.0.0",
            "191.255.255.255",
            "192.0.1.255",
            "192.0.3.0",
            "192.167.255.255",
            "192.169.0.0",
            "198.17.255.255",
            "198.20.0.0",
            "198.51.99.255",
            "198.51.101.0",
            "203.0.112.255",
            "203.0.114.0",
            "223.255.255.255",
        ];
        for ip in allowed {
            assert!(
                !is_restricted_ip(ip.parse().unwrap()),
                "{} should be allowed",
                ip
            );
        }
    }

    #[test]
    fn restricted_ipv6_ranges_including_mapped_and_link_local() {
        let blocked = [
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "::ffff:100.64.0.1",
            "::ffff:169.254.1.1",
            "::ffff:192.168.1.1",
            "::ffff:224.0.0.1",
            "::127.0.0.1",
            "64:ff9b::7f00:1",
            "64:ff9b:1::1",
            "100::1",
            "2001::1",
            "2001:2::1",
            "2001:10::1",
            "2001:20::1",
            "2001:db8::1",
            "2002::1",
            "fc00::1",
            "fdff::1",
            "fe80::1",
            "febf::1",
            "fec0::1",
            "ff00::1",
            "ffff::1",
        ];
        for ip in blocked {
            assert!(
                is_restricted_ip(ip.parse().unwrap()),
                "{} should be restricted",
                ip
            );
        }
        let allowed = [
            "::ffff:8.8.8.8",
            "::ffff:100.63.0.1",
            "::8.8.8.8",
            "2001:4860:4860::8888",
            "2001:3::1",
            "2001:30::1",
            "2001:db9::1",
            "2606:4700:4700::1111",
            "fbff::1",
            "fe00::1",
        ];
        for ip in allowed {
            assert!(
                !is_restricted_ip(ip.parse().unwrap()),
                "{} should be allowed",
                ip
            );
        }
    }

    #[test]
    fn allow_deny_and_precedence_rules() {
        with_env(&[], || {
            check_host_policy("example.com", Some(443)).unwrap();
            check_host_policy("example.com", None).unwrap();
        });

        with_env(&[(ALLOW_ENV, "example.com")], || {
            check_host_policy("example.com", Some(443)).unwrap();
            check_host_policy("EXAMPLE.COM", Some(80)).unwrap();
            check_host_policy("example.com", None).unwrap();
            assert_eq!(
                check_host_policy("other.com", Some(443)).unwrap_err().code,
                "R024"
            );
        });

        with_env(&[(ALLOW_ENV, "example.com:443")], || {
            check_host_policy("example.com", Some(443)).unwrap();
            assert_eq!(
                check_host_policy("example.com", Some(80)).unwrap_err().code,
                "R024"
            );
            assert_eq!(
                check_host_policy("example.com", None).unwrap_err().code,
                "R024"
            );
        });

        with_env(&[(ALLOW_ENV, "*")], || {
            check_host_policy("anything.test", Some(8080)).unwrap();
            check_host_policy("anything.test", None).unwrap();
        });

        with_env(&[(ALLOW_ENV, "*:443")], || {
            check_host_policy("anything.test", Some(443)).unwrap();
            assert_eq!(
                check_host_policy("anything.test", Some(80))
                    .unwrap_err()
                    .code,
                "R024"
            );
            assert_eq!(
                check_host_policy("anything.test", None).unwrap_err().code,
                "R024"
            );
        });

        with_env(&[(DENY_ENV, "bad.test")], || {
            assert_eq!(
                check_host_policy("bad.test", Some(443)).unwrap_err().code,
                "R024"
            );
            assert_eq!(
                check_host_policy("bad.test", None).unwrap_err().code,
                "R024"
            );
            check_host_policy("good.test", Some(443)).unwrap();
        });

        with_env(&[(DENY_ENV, "bad.test:443")], || {
            assert_eq!(
                check_host_policy("bad.test", Some(443)).unwrap_err().code,
                "R024"
            );
            check_host_policy("bad.test", Some(80)).unwrap();
            check_host_policy("bad.test", None).unwrap();
        });

        with_env(&[(ALLOW_ENV, "*"), (DENY_ENV, "bad.test:443")], || {
            assert_eq!(
                check_host_policy("bad.test", Some(443)).unwrap_err().code,
                "R024"
            );
            check_host_policy("bad.test", Some(80)).unwrap();
            check_host_policy("bad.test", None).unwrap();
        });

        with_env(&[(ALLOW_ENV, "*"), (DENY_ENV, "bad.test")], || {
            assert_eq!(
                check_host_policy("bad.test", Some(443)).unwrap_err().code,
                "R024"
            );
            assert_eq!(
                check_host_policy("bad.test", None).unwrap_err().code,
                "R024"
            );
        });

        with_env(&[(POLICY_ENV, "DENY"), (ALLOW_ENV, "*")], || {
            assert_eq!(
                check_host_policy("example.com", Some(443))
                    .unwrap_err()
                    .code,
                "R024"
            );
        });

        with_env(&[(POLICY_ENV, "allow")], || {
            check_host_policy("example.com", Some(443)).unwrap();
        });
    }

    #[test]
    fn ipv4_and_ipv6_pattern_matching_and_invalid_config() {
        with_env(
            &[(ALLOW_ENV, "127.0.0.1:8080, [::1]:443, ::1, localhost")],
            || {
                check_host_policy("127.0.0.1", Some(8080)).unwrap();
                assert_eq!(
                    check_host_policy("127.0.0.1", Some(8081)).unwrap_err().code,
                    "R024"
                );
                check_host_policy("[::1]", Some(443)).unwrap();
                check_host_policy("::1", Some(443)).unwrap();
                check_host_policy("::1", Some(80)).unwrap();
                check_host_policy("localhost", Some(3000)).unwrap();
                check_host_policy("localhost", None).unwrap();
            },
        );

        let bad_configs: &[&[(&str, &str)]] = &[
            &[(POLICY_ENV, "bogus")],
            &[(BLOCK_PRIVATE_ENV, "maybe")],
            &[(ALLOW_ENV, "example.com:99999")],
            &[(ALLOW_ENV, "example.com:0")],
            &[(ALLOW_ENV, "example.com:")],
            &[(ALLOW_ENV, "example.com,")],
            &[(ALLOW_ENV, "*.example.com")],
            &[(ALLOW_ENV, "user@example.com")],
            &[(DENY_ENV, "example.com:abc")],
            &[(DENY_ENV, "[::1")],
            &[(DENY_ENV, "[not-ipv6]:443")],
            &[(DENY_ENV, "example..com")],
        ];
        for vars in bad_configs {
            with_env(vars, || {
                let err = check_host_policy("example.com", Some(443)).unwrap_err();
                assert_eq!(err.code, "R024", "vars {:?}", vars);
                assert!(
                    err.message.contains("Invalid") || err.message.contains("Malformed"),
                    "unexpected error for {:?}: {}",
                    vars,
                    err.message
                );
            });
        }
    }

    #[test]
    fn mixed_public_private_dns_answer_is_rejected_when_blocking() {
        let lookup = |_host: &str, port: u16| -> io::Result<Vec<SocketAddr>> {
            Ok(vec![
                SocketAddr::new("93.184.216.34".parse().unwrap(), port),
                SocketAddr::new("127.0.0.1".parse().unwrap(), port),
            ])
        };
        with_env(&[(BLOCK_PRIVATE_ENV, "1")], || {
            let err = resolve_and_validate_with_lookup("mixed.test", 443, &lookup).unwrap_err();
            assert_eq!(err.code, "R024");
            assert!(err.message.contains("127.0.0.1"));
        });
        with_env(&[], || {
            let addrs = resolve_and_validate_with_lookup("mixed.test", 443, &lookup).unwrap();
            assert_eq!(addrs.len(), 2);
            assert!(addrs.iter().all(|a| a.port() == 443));
        });
    }

    #[test]
    fn resolve_lookup_runs_once_and_forces_requested_port() {
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let lookup = move |_host: &str, _port: u16| -> io::Result<Vec<SocketAddr>> {
            let n = c.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                Ok(vec!["93.184.216.34:1".parse().unwrap()])
            } else {
                Ok(vec!["127.0.0.1:2".parse().unwrap()])
            }
        };
        with_env(&[], || {
            let addrs = resolve_and_validate_with_lookup("once.test", 8443, &lookup).unwrap();
            assert_eq!(calls.load(Ordering::SeqCst), 1);
            assert_eq!(addrs[0].port(), 8443);
        });
    }

    #[test]
    fn deprecated_vyron_env_and_wire_header_fallback_works() {
        with_env(
            &[
                (LEGACY_ALLOW_ENV, "example.com"),
                (LEGACY_DENY_ENV, "blocked.example.com"),
            ],
            || {
                check_host_policy("example.com", Some(443)).unwrap();
                assert!(check_host_policy("blocked.example.com", Some(443)).is_err());
            },
        );

        let legacy_wire = "VYRON_NET_POLICY_V1\npolicy=deny\nallow_private=0\nallow_dns=0\nallow_http=0\nallow_tcp=0\nallow_udp=0\nallow_redirects=0\nallow_wildcards=0\nallow_any_public=0\nallow=\ndeny=\n";
        let decoded = NetworkPolicy::decode_wire(legacy_wire).unwrap();
        assert!(decoded.check_operation(NetworkOp::Http).is_err());
    }
}
