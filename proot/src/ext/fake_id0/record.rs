//! What a meta file (see [`super::meta`]) says, and what that allows. `core` only: the loader
//! includes this file with `#[path]`.

pub const TAG: &[u8] = b".proot-meta-file.";
pub const SUFFIX: &[u8] = b".meta";

/// What a meta file records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Meta {
    /// Permission bits, including set-id and sticky bits.
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
}

impl Meta {
    /// Whether `uid`, which is in the file's group or not, may access it for `want` (`4` read, `2`
    /// write, `1` execute/search).
    pub fn permits(&self, uid: u32, in_group: bool, is_dir: bool, want: u32) -> bool {
        if uid == 0 {
            return want & 1 == 0 || is_dir || self.mode & 0o111 != 0;
        }
        let bits = if uid == self.uid {
            self.mode >> 6
        } else if in_group {
            self.mode >> 3
        } else {
            self.mode
        };
        bits & 7 & want == want
    }
}

/// PRoot's `fscanf("%d %d %d ")` then `otod(mode)`. Missing fields read as `755 0 0`.
pub fn parse(text: &[u8]) -> Meta {
    let mut fields = text
        .split(|b| b.is_ascii_whitespace())
        .filter(|f| !f.is_empty())
        .map(scan_int);
    let mode = fields.next().flatten().map_or(0o755, otod);
    let uid = fields.next().flatten().unwrap_or(0);
    let gid = fields.next().flatten().unwrap_or(0);
    Meta {
        mode: mode as u32,
        uid: uid as u32,
        gid: gid as u32,
    }
}

/// A leading `%d`: optional sign then digits.
fn scan_int(s: &[u8]) -> Option<i32> {
    let (neg, digits) = match s.first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let end = digits
        .iter()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(digits.len());
    if end == 0 {
        return None;
    }
    let mut v: i32 = 0;
    for &d in &digits[..end] {
        v = v.wrapping_mul(10).wrapping_add((d - b'0') as i32);
    }
    Some(if neg { v.wrapping_neg() } else { v })
}

/// Decimal number read as octal digits (`755` to `0o755`).
pub fn otod(mut n: i32) -> i32 {
    let (mut decimal, mut pow) = (0i32, 1i32);
    while n != 0 {
        decimal = decimal.wrapping_add((n % 10).wrapping_mul(pow));
        n /= 10;
        pow = pow.wrapping_mul(8);
    }
    decimal
}
