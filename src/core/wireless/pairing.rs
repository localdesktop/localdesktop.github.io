use std::collections::{HashSet, VecDeque};
use std::fs::File;
use std::io::Read;
use std::time::{Duration, Instant};

use qrcode::{Color, EcLevel, QrCode};

/// Maximum failed PIN attempts allowed inside `RATE_LIMIT_WINDOW`.
const MAX_FAILED_ATTEMPTS: usize = 5;
const RATE_LIMIT_WINDOW: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairError {
    InvalidCredentials,
    RateLimited,
}

/// Manages the local pairing PIN, QR one-click token, brute-force throttle, and active sessions.
pub struct PairingState {
    pin_digits: String,
    qr_token: String,
    sessions: HashSet<String>,
    failed_attempts: VecDeque<Instant>,
}

impl Default for PairingState {
    fn default() -> Self {
        Self::new()
    }
}

impl PairingState {
    pub fn new() -> Self {
        Self {
            pin_digits: generate_pin_digits(),
            qr_token: generate_hex_token(16),
            sessions: HashSet::new(),
            failed_attempts: VecDeque::new(),
        }
    }

    /// 6-digit PIN formatted as `"123 456"` for display on the phone.
    pub fn formatted_pin(&self) -> String {
        format!("{} {}", &self.pin_digits[..3], &self.pin_digits[3..])
    }

    /// Raw 6-digit PIN without spaces.
    pub fn pin_digits(&self) -> &str {
        &self.pin_digits
    }

    /// Secret token embedded in the QR code URL (`/?token=...`).
    pub fn qr_token(&self) -> &str {
        &self.qr_token
    }

    /// Rotate PIN and QR token and invalidate all existing browser sessions.
    pub fn regenerate(&mut self) -> (String, String) {
        self.pin_digits = generate_pin_digits();
        self.qr_token = generate_hex_token(16);
        self.sessions.clear();
        self.failed_attempts.clear();
        (self.formatted_pin(), self.qr_token.clone())
    }

    /// Validate a 6-digit PIN (spaces/hyphens ignored) and issue a bearer session token.
    pub fn pair_with_pin(&mut self, raw_pin: &str, now: Instant) -> Result<String, PairError> {
        self.prune_failures(now);
        if self.failed_attempts.len() >= MAX_FAILED_ATTEMPTS {
            return Err(PairError::RateLimited);
        }

        let normalized: String = raw_pin.chars().filter(|c| c.is_ascii_digit()).collect();
        if normalized.len() == 6 && ct_eq(normalized.as_bytes(), self.pin_digits.as_bytes()) {
            self.failed_attempts.clear();
            return Ok(self.issue_session());
        }

        self.failed_attempts.push_back(now);
        Err(PairError::InvalidCredentials)
    }

    /// Validate a QR code token and issue a bearer session token.
    pub fn pair_with_token(&mut self, token: &str, now: Instant) -> Result<String, PairError> {
        self.prune_failures(now);
        if self.failed_attempts.len() >= MAX_FAILED_ATTEMPTS {
            return Err(PairError::RateLimited);
        }

        let trimmed = token.trim();
        if !trimmed.is_empty() && ct_eq(trimmed.as_bytes(), self.qr_token.as_bytes()) {
            self.failed_attempts.clear();
            return Ok(self.issue_session());
        }

        self.failed_attempts.push_back(now);
        Err(PairError::InvalidCredentials)
    }

    /// Check whether a bearer session token is currently valid.
    pub fn verify_session(&self, token: &str) -> bool {
        self.sessions
            .iter()
            .any(|stored| ct_eq(stored.as_bytes(), token.as_bytes()))
    }

    pub fn revoke_session(&mut self, token: &str) {
        self.sessions
            .retain(|stored| !ct_eq(stored.as_bytes(), token.as_bytes()));
    }

    fn issue_session(&mut self) -> String {
        let token = generate_hex_token(24);
        // Keep the set bounded to recent paired browsers.
        if self.sessions.len() >= 16 {
            self.sessions.clear();
        }
        self.sessions.insert(token.clone());
        token
    }

    fn prune_failures(&mut self, now: Instant) {
        while let Some(&front) = self.failed_attempts.front() {
            if now.saturating_duration_since(front) >= RATE_LIMIT_WINDOW {
                self.failed_attempts.pop_front();
            } else {
                break;
            }
        }
    }
}

/// Encode `content` (typically `http://<ip>:<port>/?token=<hex>`) into a square QR matrix.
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

fn fill_random(buf: &mut [u8]) {
    if let Ok(mut file) = File::open("/dev/urandom") {
        if file.read_exact(buf).is_ok() {
            return;
        }
    }
    // Fallback using SHA-256 over monotonic/wall clocks if /dev/urandom is unavailable.
    use sha2::{Digest, Sha256};
    let mut counter = 0u64;
    let mut offset = 0usize;
    while offset < buf.len() {
        let mut hasher = Sha256::new();
        let now_nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        hasher.update(now_nanos.to_le_bytes());
        hasher.update(std::process::id().to_le_bytes());
        hasher.update(counter.to_le_bytes());
        let digest = hasher.finalize();
        let take = (buf.len() - offset).min(digest.len());
        buf[offset..offset + take].copy_from_slice(&digest[..take]);
        offset += take;
        counter += 1;
    }
}

fn generate_pin_digits() -> String {
    let mut bytes = [0u8; 4];
    // Rejection sampling avoids modulo bias across 0..1_000_000.
    let limit = (u32::MAX / 1_000_000) * 1_000_000;
    loop {
        fill_random(&mut bytes);
        let value = u32::from_le_bytes(bytes);
        if value < limit {
            return format!("{:06}", value % 1_000_000);
        }
    }
}

fn generate_hex_token(num_bytes: usize) -> String {
    let mut bytes = vec![0u8; num_bytes];
    fill_random(&mut bytes);
    let mut out = String::with_capacity(num_bytes * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_pairing_and_rate_limiting() {
        let mut state = PairingState::new();
        let now = Instant::now();
        let formatted = state.formatted_pin();
        assert_eq!(formatted.len(), 7);
        assert_eq!(state.pin_digits().len(), 6);

        // Wrong PIN fails and triggers rate limit after 5 attempts.
        let wrong = if state.pin_digits() == "000000" {
            "111111"
        } else {
            "000000"
        };
        for _ in 0..MAX_FAILED_ATTEMPTS {
            assert_eq!(
                state.pair_with_pin(wrong, now),
                Err(PairError::InvalidCredentials)
            );
        }
        assert_eq!(
            state.pair_with_pin(&formatted, now),
            Err(PairError::RateLimited)
        );

        // After the window expires, valid PIN succeeds (spaces tolerated).
        let later = now + RATE_LIMIT_WINDOW + Duration::from_secs(1);
        let session = state
            .pair_with_pin(&formatted, later)
            .expect("valid PIN after window");
        assert!(state.verify_session(&session));

        // Regenerate invalidates prior sessions.
        let (new_pin, new_qr) = state.regenerate();
        assert!(!state.verify_session(&session));
        assert_eq!(new_pin.len(), 7);
        assert_eq!(new_qr.len(), 32);

        let qr_session = state
            .pair_with_token(&new_qr, later)
            .expect("valid QR token");
        assert!(state.verify_session(&qr_session));
    }

    #[test]
    fn qr_matrix_is_square_and_non_empty() {
        let (width, modules) =
            generate_qr_matrix("http://192.168.1.42:8080/?token=0123456789abcdef").unwrap();
        assert!(width >= 21);
        assert_eq!(modules.len(), width * width);
        assert!(modules.contains(&1));
        assert!(modules.contains(&0));
    }
}
