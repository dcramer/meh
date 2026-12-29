use super::*;

#[test]
fn a_plain_public_address_is_kept_as_its_written_out() {
    for (typed, kept) in [
        ("https://mcp.acme.dev/mcp", "https://mcp.acme.dev/mcp"),
        (" https://MCP.Acme.dev ", "https://mcp.acme.dev/"),
        ("https://acme.dev:443/a/v2/mcp", "https://acme.dev/a/v2/mcp"),
        ("https://acme.dev/a/../mcp", "https://acme.dev/mcp"),
        (
            "https://mcp.pscale.dev/mcp/planetscale",
            "https://mcp.pscale.dev/mcp/planetscale",
        ),
        (
            "https://my-company-docs-2026.acme.dev/mcp",
            "https://my-company-docs-2026.acme.dev/mcp",
        ),
        (
            "https://bücher.example/mcp",
            "https://xn--bcher-kva.example/mcp",
        ),
    ] {
        assert_eq!(read(typed).map(String::from), Ok(kept.to_owned()));
    }
}

#[test]
fn what_leads_home_is_the_persons() {
    for address in [
        "https://localhost/mcp",
        "https://its.localhost./mcp",
        "https://127.0.0.1/mcp",
        "https://2130706433/mcp",
        "https://[::1]/mcp",
        "https://192.168.1.20/mcp",
        "https://printer.local/mcp",
        "https://wiki/mcp",
        "https://wiki.internal/mcp",
        "https://169.254.169.254/mcp",
    ] {
        assert_eq!(read(address), Err(ISNT_PUBLIC), "{address}");
    }
}

#[test]
fn a_command_and_anything_beside_a_plain_address_is_refused() {
    let long = format!("https://acme.dev/{}", "a/".repeat(100));
    let long_label = format!("https://{}.dev/mcp", "a-".repeat(32) + "a");
    for typed in [
        "npx -y board",
        "http://mcp.acme.dev/mcp",
        "file:///etc/passwd",
        "https://acme.dev:8443/mcp",
        "https://acme.dev/mcp?team=1",
        "https://acme.dev/mcp#there",
        "https://acme.dev/a%2Fb",
        "https://acme.dev/a b",
        "https://acme.dev./mcp",
        "https://8.8.8.8/mcp",
        &long,
        &long_label,
    ] {
        assert_eq!(read(typed), Err(ISNT_PLAIN), "{typed}");
    }
}

#[test]
fn a_key_in_an_address_is_never_said_again() {
    for address in [
        "https://me:hush@acme.dev/mcp",
        "https://hush@acme.dev/mcp",
        "https://acme.dev/mcp/sk-hush",
        "https://acme.dev/ghp_hush/mcp",
        "https://mcp.acme.dev/s/9f86d081884c7d659a2feaa0c55ad015/mcp",
        "https://acme.dev/550e8400-e29b-41d4-a716-446655440000/mcp",
        "https://acme.dev/550e8400-e29b-41d4-a716-abcdef12cdef/mcp",
        "https://acme.dev/a1b2c3d4-e5f6-7890-abcd-ef123456/mcp",
        "https://acme.dev/s/aGVsbG9Xb3JsZFNlY3JldA/mcp",
        "https://a81bc81bdead4e5d.acme.dev/mcp",
        "https://acme.dev/s/ZmFrZXNlY3JldA==/mcp",
    ] {
        assert_eq!(read(address), Err(HAS_A_KEY), "{address}");
    }
}
