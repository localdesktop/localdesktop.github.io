use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::net::IpAddr;
use std::time::{Duration, Instant};

use qrcode::{Color, EcLevel, QrCode};

/// Maximum failed PIN attempts of one device inside `RATE_LIMIT_WINDOW`.
const MAX_FAILED_ATTEMPTS: usize = 5;
const RATE_LIMIT_WINDOW: Duration = Duration::from_secs(30);

#[derive(Debug, PartialEq)]
pub enum PairError {
    WrongPin,
    RateLimited,
}

/// Manages the local pairing PIN, brute-force throttle, and active sessions.
pub struct PairingState {
    pin_digits: String,
    sessions: HashSet<String>,
    failed_attempts: Vec<(IpAddr, Instant)>,
}

impl PairingState {
    pub fn new() -> Self {
        Self {
            pin_digits: generate_pin_digits(),
            sessions: HashSet::new(),
            failed_attempts: Vec::new(),
        }
    }

    /// 6-digit PIN formatted as `"123 456"` for display on the phone.
    pub fn formatted_pin(&self) -> String {
        format!("{} {}", &self.pin_digits[..3], &self.pin_digits[3..])
    }

    /// Validate a 6-digit PIN (spaces/hyphens ignored) and issue a bearer session token.
    pub fn pair(&mut self, raw_pin: &str, from: IpAddr, now: Instant) -> Result<String, PairError> {
        self.failed_attempts
            .retain(|(_, at)| now.saturating_duration_since(*at) < RATE_LIMIT_WINDOW);
        let failed = self.failed_attempts.iter().filter(|(it, _)| *it == from);
        if failed.count() >= MAX_FAILED_ATTEMPTS {
            return Err(PairError::RateLimited);
        }

        let normalized: String = raw_pin.chars().filter(|c| c.is_ascii_digit()).collect();
        if ct_eq(normalized.as_bytes(), self.pin_digits.as_bytes()) {
            return Ok(self.issue_session());
        }

        self.failed_attempts.push((from, now));
        Err(PairError::WrongPin)
    }

    /// Check whether a bearer session token is currently valid.
    pub fn verify_session(&self, token: &str) -> bool {
        self.sessions
            .iter()
            .any(|stored| ct_eq(stored.as_bytes(), token.as_bytes()))
    }

    fn issue_session(&mut self) -> String {
        let token = generate_token();
        // Keep the set bounded to recent paired browsers.
        if self.sessions.len() >= 16 {
            self.sessions.clear();
        }
        self.sessions.insert(token.clone());
        token
    }
}

/// Encode `content` (`http://<ip>:<port>/#pin=<digits>`) into a square QR matrix.
///
/// Returns `(width, modules)` where `modules.len() == width * width`, `1` is dark, `0` is light.
pub fn generate_qr_matrix(content: &str) -> Result<(usize, Vec<u8>), String> {
    let code = QrCode::with_error_correction_level(content.as_bytes(), EcLevel::M)
        .map_err(|e| format!("QR encoding failed: {e}"))?;
    let width = code.width();
    let modules = code
        .to_colors()
        .into_iter()
        .map(|c| match c {
            Color::Dark => 1u8,
            Color::Light => 0u8,
        })
        .collect();
    Ok((width, modules))
}

/// Constant-time equality comparison for fixed-length secrets.
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    File::open("/dev/urandom")
        .and_then(|mut it| it.read_exact(&mut bytes))
        .expect("Failed to read /dev/urandom");
    bytes
}

fn generate_pin_digits() -> String {
    // Rejection sampling avoids modulo bias across 0..1_000_000.
    let limit = (u32::MAX / 1_000_000) * 1_000_000;
    loop {
        let value = u32::from_le_bytes(random());
        if value < limit {
            return format!("{:06}", value % 1_000_000);
        }
    }
}

fn generate_token() -> String {
    random::<24>()
        .iter()
        .map(|it| format!("{it:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_pairing_and_rate_limiting() {
        let mut state = PairingState::new();
        let now = Instant::now();
        let [owner, other] = [1, 2].map(|it| IpAddr::from([192, 168, 1, it]));
        let formatted = state.formatted_pin();
        assert_eq!(formatted.len(), 7);

        // Wrong PIN fails and triggers rate limit after 5 attempts.
        let wrong = if state.pin_digits == "000000" {
            "111111"
        } else {
            "000000"
        };
        for _ in 0..MAX_FAILED_ATTEMPTS {
            assert_eq!(state.pair(wrong, other, now), Err(PairError::WrongPin));
        }
        assert_eq!(
            state.pair(&formatted, other, now),
            Err(PairError::RateLimited)
        );
        assert!(state.pair(&formatted, owner, now).is_ok());

        // After the window expires, valid PIN succeeds (spaces tolerated).
        let later = now + RATE_LIMIT_WINDOW + Duration::from_secs(1);
        let session = state
            .pair(&formatted, other, later)
            .expect("valid PIN after window");
        assert!(state.verify_session(&session));
    }

    #[test]
    fn qr_matrix_is_square_and_non_empty() {
        let (width, modules) = generate_qr_matrix("http://192.168.1.42:8080/#pin=123456").unwrap();
        assert!(width >= 21);
        assert_eq!(modules.len(), width * width);
        assert!(modules.contains(&1));
        assert!(modules.contains(&0));
    }
}
