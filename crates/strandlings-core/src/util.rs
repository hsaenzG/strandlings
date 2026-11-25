use sha2::{Digest, Sha256};

/// Stable 64-bit hash of a list of strings (SHA-256, first 8 bytes). Used for every "random but
/// reproducible" decision: starter items, quest sequences, tastes, offline activity choice.
pub fn h64(parts: &[&str]) -> u64 {
    let mut h = Sha256::new();
    for p in parts {
        h.update((p.len() as u32).to_le_bytes());
        h.update(p.as_bytes());
    }
    let d = h.finalize();
    u64::from_le_bytes([d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]])
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Strips control characters, collapses whitespace and truncates to `max` chars.
/// Applied to every string that reaches the display, memory or public profile.
pub fn sanitize_text(s: &str, max: usize) -> String {
    let cleaned: String = s.chars().filter(|c| !c.is_control() || *c == ' ').collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(max).collect()
}

/// `GEN-0001` style serials. Valid range is 1..=9999.
pub fn parse_serial(s: &str) -> Option<u32> {
    let digits = s.strip_prefix("GEN-")?;
    if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: u32 = digits.parse().ok()?;
    (1..=9999).contains(&n).then_some(n)
}

pub fn format_serial(n: u32) -> String {
    format!("GEN-{n:04}")
}

pub fn valid_agent_id(s: &str) -> bool {
    let b = s.as_bytes();
    (3..=24).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// Names must fit the badge font (printable ASCII) and the share card.
pub fn valid_name(s: &str) -> bool {
    let n = s.chars().count();
    (1..=16).contains(&n)
        && s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '_' || c == '-')
}
