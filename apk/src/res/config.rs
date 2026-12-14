use anyhow::{bail, Result};

use super::pb::Pb;

/// `ResTable_config`, the qualifiers of a resource directory.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Config {
    pub mcc: u16,
    pub mnc: u16,
    pub language: [u8; 2],
    pub country: [u8; 2],
    pub script: [u8; 4],
    pub variant: [u8; 8],
    pub density: u16,
    pub touchscreen: u8,
    pub orientation: u8,
    pub input_flags: u8,
    pub navigation: u8,
    pub keyboard: u8,
    pub sdk: u16,
    pub layout: u8,
    pub layout2: u8,
    pub color_mode: u8,
    pub ui_mode: u8,
    pub smallest_width: u16,
    pub height_dp: u16,
    pub width_dp: u16,
}

const DENSITIES: &[(&str, u16)] = &[
    ("ldpi", 120),
    ("mdpi", 160),
    ("tvdpi", 213),
    ("hdpi", 240),
    ("xhdpi", 320),
    ("xxhdpi", 480),
    ("xxxhdpi", 640),
    ("anydpi", 0xfffe),
    ("nodpi", 0xffff),
];

fn num(s: &str, prefix: &str, suffix: &str) -> Option<u16> {
    let n = s.strip_prefix(prefix)?.strip_suffix(suffix)?;
    (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then(|| n.parse().ok()).flatten()
}

fn pick(s: &str, names: &[&str], values: &[u8]) -> Option<u8> {
    names.iter().position(|n| *n == s).map(|i| values[i])
}

fn pack(s: &str, base: u8) -> [u8; 2] {
    let b = s.as_bytes();
    if b.len() == 2 {
        return [b[0], b[1]];
    }
    let (x, y, z) = (b[0].wrapping_sub(base) & 0x7f, b[1].wrapping_sub(base) & 0x7f, b[2].wrapping_sub(base) & 0x7f);
    [0x80 | (z << 2) | (y >> 3), (y << 5) | x]
}

fn unpack(p: [u8; 2], base: u8) -> String {
    if p[0] & 0x80 == 0 {
        return String::from_utf8_lossy(&p).into();
    }
    let (x, y, z) = (p[1] & 0x1f, ((p[1] & 0xe0) >> 5) | ((p[0] & 0x03) << 3), (p[0] & 0x7c) >> 2);
    [x, y, z].iter().map(|c| (c + base) as char).collect()
}

fn copy<const N: usize>(s: &str) -> [u8; N] {
    let mut out = [0; N];
    out[..s.len().min(N)].copy_from_slice(&s.as_bytes()[..s.len().min(N)]);
    out
}

impl Config {
    /// Parses the qualifiers of a directory name (`pt-rBR-night-hdpi-v21`) in aapt2's order.
    pub fn parse(qualifiers: &str) -> Result<Config> {
        let mut c = Config::default();
        if qualifiers.is_empty() {
            return Ok(c);
        }
        let parts: Vec<String> = qualifiers.split('-').map(str::to_ascii_lowercase).collect();
        let (mut i, mut stage) = (0, 0);
        'parts: while i < parts.len() {
            let p = parts[i].as_str();
            while stage < 24 {
                stage += 1;
                if stage == 3 {
                    let n = c.locale(&parts[i..]);
                    if n > 0 {
                        i += n;
                        continue 'parts;
                    }
                    continue;
                }
                if c.qualifier(stage, p) {
                    i += 1;
                    continue 'parts;
                }
            }
            bail!("unknown or misplaced qualifier `{}` in `{qualifiers}`", parts[i]);
        }
        Ok(c)
    }

    fn locale(&mut self, parts: &[String]) -> usize {
        let p = &parts[0];
        if let Some(tag) = p.strip_prefix("b+") {
            let sub: Vec<&str> = tag.split('+').collect();
            let lang = sub[0];
            if !(2..=3).contains(&lang.len()) || !lang.bytes().all(|b| b.is_ascii_alphabetic()) {
                return 0;
            }
            self.language = pack(lang, b'a');
            for s in &sub[1..] {
                match s.len() {
                    2 | 3 => self.country = pack(&s.to_ascii_uppercase(), b'0'),
                    4 if s.as_bytes()[0].is_ascii_alphabetic() => {
                        self.script = copy(&(s[..1].to_ascii_uppercase() + &s[1..]));
                    }
                    4..=8 => self.variant = copy(s),
                    _ => return 0,
                }
            }
            return 1;
        }
        if !(2..=3).contains(&p.len()) || !p.bytes().all(|b| b.is_ascii_alphabetic()) || p == "car" {
            return 0;
        }
        self.language = pack(p, b'a');
        match parts.get(1) {
            Some(r) if r.len() == 3 && r.starts_with('r') => {
                self.country = pack(&r[1..].to_ascii_uppercase(), b'0');
                2
            }
            _ => 1,
        }
    }

    fn qualifier(&mut self, stage: u32, p: &str) -> bool {
        let set8 = |f: &mut u8, mask: u8, v: Option<u8>| v.map(|v| *f = (*f & !mask) | v).is_some();
        match stage {
            1 => num(p, "mcc", "").map(|n| self.mcc = n).is_some(),
            2 => num(p, "mnc", "").map(|n| self.mnc = if n == 0 { 0xffff } else { n }).is_some(),
            4 => set8(&mut self.layout, 0xc0, pick(p, &["ldltr", "ldrtl"], &[0x40, 0x80])),
            5 => num(p, "sw", "dp").map(|n| self.smallest_width = n).is_some(),
            6 => num(p, "w", "dp").map(|n| self.width_dp = n).is_some(),
            7 => num(p, "h", "dp").map(|n| self.height_dp = n).is_some(),
            8 => set8(&mut self.layout, 0x0f, pick(p, &["small", "normal", "large", "xlarge"], &[1, 2, 3, 4])),
            9 => set8(&mut self.layout, 0x30, pick(p, &["notlong", "long"], &[0x10, 0x20])),
            10 => set8(&mut self.layout2, 0x03, pick(p, &["notround", "round"], &[1, 2])),
            11 => set8(&mut self.color_mode, 0x03, pick(p, &["nowidecg", "widecg"], &[1, 2])),
            12 => set8(&mut self.color_mode, 0x0c, pick(p, &["lowdr", "highdr"], &[4, 8])),
            13 => set8(&mut self.orientation, 0xff, pick(p, &["port", "land", "square"], &[1, 2, 3])),
            14 => set8(
                &mut self.ui_mode,
                0x0f,
                pick(p, &["desk", "car", "television", "appliance", "watch", "vrheadset"], &[2, 3, 4, 5, 6, 7]),
            ),
            15 => set8(&mut self.ui_mode, 0x30, pick(p, &["notnight", "night"], &[0x10, 0x20])),
            16 => DENSITIES
                .iter()
                .find(|d| d.0 == p)
                .map(|d| d.1)
                .or_else(|| num(p, "", "dpi"))
                .map(|d| self.density = d)
                .is_some(),
            17 => set8(&mut self.touchscreen, 0xff, pick(p, &["notouch", "stylus", "finger"], &[1, 2, 3])),
            18 => set8(&mut self.input_flags, 0x03, pick(p, &["keysexposed", "keyshidden", "keyssoft"], &[1, 2, 3])),
            19 => set8(&mut self.keyboard, 0xff, pick(p, &["nokeys", "qwerty", "12key"], &[1, 2, 3])),
            20 => set8(&mut self.input_flags, 0x0c, pick(p, &["navexposed", "navhidden"], &[4, 8])),
            21 => set8(&mut self.navigation, 0xff, pick(p, &["nonav", "dpad", "trackball", "wheel"], &[1, 2, 3, 4])),
            24 => num(p, "v", "").map(|n| self.sdk = n).is_some(),
            _ => false,
        }
    }

    /// The 64-byte `ResTable_config`.
    pub fn to_bin(self) -> [u8; 64] {
        let mut b = [0u8; 64];
        let mut put = |at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
        put(0, &64u32.to_le_bytes());
        put(4, &self.mcc.to_le_bytes());
        put(6, &self.mnc.to_le_bytes());
        put(8, &self.language);
        put(10, &self.country);
        put(12, &[self.orientation, self.touchscreen]);
        put(14, &self.density.to_le_bytes());
        put(16, &[self.keyboard, self.navigation, self.input_flags]);
        put(24, &self.sdk.to_le_bytes());
        put(28, &[self.layout, self.ui_mode]);
        put(30, &self.smallest_width.to_le_bytes());
        put(32, &self.width_dp.to_le_bytes());
        put(34, &self.height_dp.to_le_bytes());
        put(36, &self.script);
        put(40, &self.variant);
        put(48, &[self.layout2, self.color_mode]);
        b
    }

    pub fn bcp47(&self) -> String {
        let mut parts = vec![];
        if self.language[0] != 0 {
            parts.push(unpack(self.language, b'a'));
        }
        if self.script[0] != 0 {
            parts.push(String::from_utf8_lossy(&self.script).into());
        }
        if self.country[0] != 0 {
            parts.push(unpack(self.country, b'0'));
        }
        if self.variant[0] != 0 {
            parts.push(String::from_utf8_lossy(&self.variant).trim_end_matches('\0').into());
        }
        parts.join("-")
    }

    /// `ResTable_config::diff`, the `CONFIG_*` bits in which two configs differ.
    pub fn diff(&self, o: &Config) -> u32 {
        let checks = [
            (self.mcc != o.mcc, 0x0001),
            (self.mnc != o.mnc, 0x0002),
            ((self.language, self.country, self.script, self.variant) != (o.language, o.country, o.script, o.variant), 0x0004),
            (self.touchscreen != o.touchscreen, 0x0008),
            (self.keyboard != o.keyboard, 0x0010),
            ((self.input_flags ^ o.input_flags) & 0x0f != 0, 0x0020),
            (self.navigation != o.navigation, 0x0040),
            (self.orientation != o.orientation, 0x0080),
            (self.density != o.density, 0x0100),
            ((self.width_dp, self.height_dp) != (o.width_dp, o.height_dp), 0x0200),
            (self.sdk != o.sdk, 0x0400),
            ((self.layout ^ o.layout) & 0x3f != 0, 0x0800),
            (self.ui_mode != o.ui_mode, 0x1000),
            (self.smallest_width != o.smallest_width, 0x2000),
            ((self.layout ^ o.layout) & 0xc0 != 0, 0x4000),
            ((self.layout2 ^ o.layout2) & 0x03 != 0, 0x8000),
            (self.color_mode != o.color_mode, 0x10000),
        ];
        checks.iter().filter(|c| c.0).fold(0, |acc, c| acc | c.1)
    }

    /// `aapt.pb.Configuration`.
    pub fn to_pb(self, pb: &mut Pb) {
        // Binary two-bit fields where 1 is "no" and 2 is "yes" map to proto enums where 1 is "yes".
        let flip = |v: u8| match v {
            1 => 2,
            2 => 1,
            v => v,
        } as u64;
        pb.uint(1, self.mcc as u64)
            .uint(2, self.mnc as u64)
            .str(3, &self.bcp47())
            .uint(4, (self.layout >> 6) as u64)
            .uint(7, self.width_dp as u64)
            .uint(8, self.height_dp as u64)
            .uint(9, self.smallest_width as u64)
            .uint(10, (self.layout & 0x0f) as u64)
            .uint(11, flip((self.layout >> 4) & 3))
            .uint(12, flip(self.layout2 & 3))
            .uint(13, flip(self.color_mode & 3))
            .uint(14, flip((self.color_mode >> 2) & 3))
            .uint(15, self.orientation as u64)
            .uint(16, (self.ui_mode & 0x0f) as u64)
            .uint(17, flip((self.ui_mode >> 4) & 3))
            .uint(18, self.density as u64)
            .uint(19, self.touchscreen as u64)
            .uint(20, (self.input_flags & 3) as u64)
            .uint(21, self.keyboard as u64)
            .uint(22, ((self.input_flags >> 2) & 3) as u64)
            .uint(23, self.navigation as u64)
            .uint(24, self.sdk as u64);
    }
}
