/// A minimal protobuf writer. Scalars equal to their default are skipped (proto3), except through
/// the `*_always` variants that `oneof` members need.
#[derive(Default)]
pub struct Pb(pub Vec<u8>);

impl Pb {
    fn varint(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.0.push(v as u8 | 0x80);
            v >>= 7;
        }
        self.0.push(v as u8);
    }

    fn key(&mut self, field: u32, wire: u8) {
        self.varint((field as u64) << 3 | wire as u64);
    }

    pub fn uint_always(&mut self, field: u32, v: u64) -> &mut Self {
        self.key(field, 0);
        self.varint(v);
        self
    }

    pub fn uint(&mut self, field: u32, v: u64) -> &mut Self {
        if v != 0 {
            self.uint_always(field, v);
        }
        self
    }

    pub fn fixed32_always(&mut self, field: u32, v: u32) -> &mut Self {
        self.key(field, 5);
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }

    pub fn bytes_always(&mut self, field: u32, b: &[u8]) -> &mut Self {
        self.key(field, 2);
        self.varint(b.len() as u64);
        self.0.extend_from_slice(b);
        self
    }

    pub fn str(&mut self, field: u32, s: &str) -> &mut Self {
        if !s.is_empty() {
            self.bytes_always(field, s.as_bytes());
        }
        self
    }

    pub fn msg(&mut self, field: u32, build: impl FnOnce(&mut Pb)) -> &mut Self {
        let mut m = Pb::default();
        build(&mut m);
        self.bytes_always(field, &m.0)
    }
}

/// `android.bundle.BundleConfig`: the bundletool version, and native libraries kept compressed so
/// they are still extracted to the library directory (the manifest sets `extractNativeLibs`).
pub fn bundle_config() -> Vec<u8> {
    let mut pb = Pb::default();
    pb.msg(1, |b| {
        b.str(2, "1.18.1");
    })
    .msg(2, |o| {
        o.msg(2, |_| {});
    });
    pb.0
}

/// `android.bundle.NativeLibraries` with one `lib/<abi>` directory per ABI.
pub fn native(abis: &[&str]) -> Vec<u8> {
    let mut pb = Pb::default();
    for abi in abis {
        let alias = match *abi {
            "armeabi" => 1,
            "armeabi-v7a" => 2,
            "arm64-v8a" => 3,
            "x86" => 4,
            "x86_64" => 5,
            "mips" => 6,
            "mips64" => 7,
            "riscv64" => 8,
            _ => 0,
        };
        pb.msg(1, |d| {
            d.str(1, &format!("lib/{abi}")).msg(2, |t| {
                t.msg(1, |a| {
                    a.uint(1, alias);
                });
            });
        });
    }
    pb.0
}
