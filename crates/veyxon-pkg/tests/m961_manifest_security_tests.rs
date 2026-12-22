use std::path::Path;

use veyxon_pkg::Manifest;

fn parse_with_net(net_block: &str) -> Result<Manifest, veyxon_pkg::PkgError> {
    let raw = format!(
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"1\"\n\n{}",
        net_block
    );
    Manifest::parse_str(&raw, Path::new("veyxon.toml"))
}

#[test]
fn missing_network_section_defaults_to_none() {
    let m = parse_with_net("").unwrap();
    assert!(m.permissions.network.is_none());
}

#[test]
fn default_network_section_fields_are_fail_closed() {
    let m = parse_with_net("[permissions.network]").unwrap();
    let net = m.permissions.network.unwrap();
    assert_eq!(net.policy, "deny");
    assert!(net.allow.is_empty());
    assert!(net.deny.is_empty());
    assert!(!net.allow_private);
    assert!(!net.allow_dns);
    assert!(!net.allow_http);
    assert!(!net.allow_tcp);
    assert!(!net.allow_udp);
    assert!(!net.allow_redirects);
    assert!(!net.allow_wildcards);
}

#[test]
fn unknown_fields_and_invalid_policies_are_rejected() {
    assert_eq!(
        parse_with_net("[permissions.network]\nunknown_flag = true\n")
            .unwrap_err()
            .code,
        "PKG002"
    );
    assert_eq!(
        parse_with_net("[permissions.fs]\nallow = [\"/\"]\n")
            .unwrap_err()
            .code,
        "PKG002"
    );
    assert_eq!(
        parse_with_net("[permissions.network]\npolicy = \"permissive\"\n")
            .unwrap_err()
            .code,
        "PKG002"
    );
}

#[test]
fn invalid_hosts_ports_ipv6_and_unapproved_wildcards_are_rejected() {
    let bad_entries = [
        "allow = [\"example.com.\"]",
        "allow = [\".example.com\"]",
        "allow = [\"example..com\"]",
        "allow = [\"bad-.example.com\"]",
        "allow = [\"user@example.com\"]",
        "allow = [\"example.com/path\"]",
        "allow = [\"127.1\"]",
        "allow = [\"2130706433\"]",
        "allow = [\"0x7f000001\"]",
        "allow = [\"example.com:0\"]",
        "allow = [\"example.com:65536\"]",
        "allow = [\"example.com:abc\"]",
        "allow = [\"example.com:\"]",
        "allow = [\"[::1\"]",
        "allow = [\"[not-ipv6]:443\"]",
        "allow = [\"*\"]",
        "allow = [\"*:443\"]",
        "allow = [\"*.example.com\"]",
        "deny = [\"*.example.com\"]",
    ];
    for line in bad_entries {
        let toml = format!("[permissions.network]\npolicy = \"allow\"\n{}\n", line);
        let err = parse_with_net(&toml).expect_err(&format!("must reject: {}", line));
        assert_eq!(
            err.code, "PKG002",
            "unexpected error for {}: {:?}",
            line, err
        );
    }
}

#[test]
fn valid_manifest_entries_and_explicit_wildcards_parse_cleanly() {
    let m = parse_with_net(
        r#"[permissions.network]
policy = "allow"
allow = ["api.example.com:443", "192.0.2.10:8080", "[2001:db8::1]:443", "*.cdn.example.com"]
deny = ["169.254.169.254"]
allow_private = false
allow_dns = true
allow_http = true
allow_tcp = false
allow_udp = false
allow_redirects = false
allow_wildcards = true
"#,
    )
    .unwrap();
    let net = m.permissions.network.unwrap();
    assert_eq!(net.policy, "allow");
    assert_eq!(net.allow.len(), 4);
    assert!(net.allow_wildcards);
    assert!(!net.allow_private);
    assert!(!net.allow_redirects);
}
