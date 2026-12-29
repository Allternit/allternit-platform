//! LUKS2 state partition (plan step 30b). Pure logic only, so the tests run on any host;
//! `linux.rs` reads the header and makes the dm-crypt device.
//!
//! PID 1 has no cryptsetup. It reads the LUKS2 header (binary header + JSON area), takes the
//! data segment (offset, cipher, sector size, IV tweak), and loads a `crypt` device-mapper
//! table with the volume key. Key sources (step 146, see `tpm::unlock_order`): the TPM-sealed
//! key on the ESP, the TEST ONLY key file baked into dev/CI initramfs images
//! (`/etc/allternit/TEST-ONLY-state.key`, never in `mkimage --release`), and the recovery
//! passphrase, checked here through keyslot 0 (argon2id, LUKS1 AF, `keyslot_table`).
//! Step 31: the volume key is checked against the LUKS2 digest (PBKDF2-HMAC-SHA256 over the
//! key, as cryptsetup stores it in the header JSON) before dm-crypt is set up; the ext4
//! superblock read behind the new device stays as a second check.

use serde_json::Value;
use sha2::{Digest as _, Sha256};

pub const MAGIC: &[u8; 6] = b"LUKS\xba\xbe";
/// The binary header is 4096 bytes; the JSON area follows it.
pub const BIN_HEADER: usize = 4096;
/// Largest LUKS2 header (binary + JSON) the spec allows.
const MAX_HEADER: u64 = 4 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// Byte offset of the encrypted data on the partition.
    pub offset: u64,
    /// Encrypted size in bytes; `None` = to the end of the partition ("dynamic").
    pub size: Option<u64>,
    pub iv_tweak: u64,
    /// dm-crypt cipher spec, e.g. `aes-xts-plain64`.
    pub encryption: String,
    pub sector_size: u64,
    /// Volume key length in bytes (from the keyslots).
    pub key_size: usize,
}

pub fn is_luks(buf: &[u8]) -> bool {
    buf.len() >= 8 && &buf[..6] == MAGIC
}

/// Total header size (binary + JSON) from the first 4096 bytes of the partition.
pub fn header_size(bin: &[u8]) -> Result<u64, String> {
    if bin.len() < 16 || !is_luks(bin) {
        return Err("no LUKS magic".into());
    }
    let version = u16::from_be_bytes([bin[6], bin[7]]);
    if version != 2 {
        return Err(format!("LUKS version {version}, want 2"));
    }
    let size = u64::from_be_bytes(bin[8..16].try_into().unwrap());
    if size <= BIN_HEADER as u64 || size > MAX_HEADER {
        return Err(format!("bad LUKS2 header size {size}"));
    }
    Ok(size)
}

fn num(v: &Value, what: &str) -> Result<u64, String> {
    match v {
        Value::String(s) => s.parse::<u64>().map_err(|_| format!("{what} is not a number: {s}")),
        Value::Number(n) => n.as_u64().ok_or_else(|| format!("{what} is not a whole number")),
        _ => Err(format!("{what} is missing")),
    }
}

fn header_json(hdr: &[u8]) -> Result<Value, String> {
    let size = header_size(hdr)? as usize;
    if hdr.len() < size {
        return Err(format!("header is {size} bytes, have {}", hdr.len()));
    }
    let area = &hdr[BIN_HEADER..size];
    let end = area.iter().position(|&b| b == 0).unwrap_or(area.len());
    serde_json::from_slice(&area[..end]).map_err(|e| format!("LUKS2 JSON: {e}"))
}

/// Data segment 0 of a LUKS2 header (`hdr` = the whole header, `header_size` bytes).
pub fn parse(hdr: &[u8]) -> Result<Segment, String> {
    let json = header_json(hdr)?;
    let seg = json.pointer("/segments/0").ok_or("no data segment 0")?;
    if seg["type"].as_str() != Some("crypt") {
        return Err("segment 0 is not a crypt segment".into());
    }
    let offset = num(&seg["offset"], "segment offset")?;
    let size = match &seg["size"] {
        Value::String(s) if s == "dynamic" => None,
        v => Some(num(v, "segment size")?),
    };
    let iv_tweak = if seg["iv_tweak"].is_null() { 0 } else { num(&seg["iv_tweak"], "iv_tweak")? };
    let encryption = seg["encryption"].as_str().ok_or("segment has no encryption")?.to_string();
    if encryption.is_empty() || encryption.contains(char::is_whitespace) {
        return Err("bad cipher spec".into());
    }
    let sector_size = if seg["sector_size"].is_null() { 512 } else { num(&seg["sector_size"], "sector_size")? };
    if !(512..=4096).contains(&sector_size) || !sector_size.is_power_of_two() {
        return Err(format!("bad sector size {sector_size}"));
    }
    if offset % 512 != 0 || offset == 0 {
        return Err(format!("segment offset {offset} is not a positive multiple of 512"));
    }
    let key_size = json["keyslots"]
        .as_object()
        .and_then(|m| m.values().find_map(|k| k["key_size"].as_u64()))
        .ok_or("no keyslot with a key_size")? as usize;
    if key_size == 0 || key_size > 128 {
        return Err(format!("bad key size {key_size}"));
    }
    Ok(Segment { offset, size, iv_tweak, encryption, sector_size, key_size })
}

impl Segment {
    /// (length in 512-byte sectors, `crypt` target parameters) over `dev` (`dev_bytes` long).
    pub fn table(&self, dev: &str, dev_bytes: u64, key: &[u8]) -> Result<(u64, String), String> {
        if key.len() != self.key_size {
            return Err(format!("key is {} bytes, the header wants {}", key.len(), self.key_size));
        }
        if dev_bytes <= self.offset {
            return Err(format!("partition ({dev_bytes} bytes) ends before the data segment"));
        }
        let bytes = match self.size {
            Some(s) if self.offset + s <= dev_bytes => s,
            Some(s) => return Err(format!("segment size {s} runs past the partition")),
            None => dev_bytes - self.offset,
        };
        let bytes = bytes - bytes % self.sector_size;
        if bytes == 0 {
            return Err("empty data segment".into());
        }
        let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
        let mut p = format!("{} {hex} {} {dev} {}", self.encryption, self.iv_tweak, self.offset / 512);
        if self.sector_size != 512 {
            p.push_str(&format!(" 1 sector_size:{}", self.sector_size));
        }
        Ok((bytes / 512, p))
    }
}

/// The PBKDF2 digest that vouches for the volume key of data segment 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyDigest {
    pub iterations: u32,
    pub salt: Vec<u8>,
    pub digest: Vec<u8>,
}

/// Standard base64 (with padding), which is how LUKS2 stores salts and digests.
pub fn b64_decode(s: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return Err("bad base64 in the LUKS2 header".into()),
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

/// The digest entry for segment 0 (type pbkdf2, hash sha256).
pub fn key_digest(hdr: &[u8]) -> Result<KeyDigest, String> {
    let json = header_json(hdr)?;
    let digests = json["digests"].as_object().ok_or("no digests in the LUKS2 header")?;
    let d = digests
        .values()
        .find(|d| {
            d["type"].as_str() == Some("pbkdf2")
                && d["segments"].as_array().map_or(false, |s| s.iter().any(|x| x.as_str() == Some("0")))
        })
        .ok_or("no pbkdf2 digest for data segment 0")?;
    if d["hash"].as_str() != Some("sha256") {
        return Err("LUKS2 digest hash is not sha256".into());
    }
    let iterations = d["iterations"].as_u64().filter(|&n| n > 0 && n <= u32::MAX as u64).ok_or("bad digest iterations")? as u32;
    let salt = b64_decode(d["salt"].as_str().ok_or("digest has no salt")?)?;
    let digest = b64_decode(d["digest"].as_str().ok_or("digest has no digest")?)?;
    if digest.is_empty() || digest.len() > 32 || salt.is_empty() {
        return Err("bad LUKS2 digest".into());
    }
    Ok(KeyDigest { iterations, salt, digest })
}

fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let (mut ipad, mut opad) = ([0x36u8; 64], [0x5cu8; 64]);
    for i in 0..64 {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut h = Sha256::new();
    h.update(ipad);
    for p in parts {
        h.update(p);
    }
    let inner = h.finalize();
    let mut h = Sha256::new();
    h.update(opad);
    h.update(inner);
    let mut out = [0u8; 32];
    out.copy_from_slice(&h.finalize());
    out
}

/// PBKDF2-HMAC-SHA256.
pub fn pbkdf2_sha256(password: &[u8], salt: &[u8], iterations: u32, len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len + 32);
    let mut block = 1u32;
    while out.len() < len {
        let mut u = hmac_sha256(password, &[salt, &block.to_be_bytes()]);
        let mut t = u;
        for _ in 1..iterations {
            u = hmac_sha256(password, &[&u]);
            for (a, b) in t.iter_mut().zip(u.iter()) {
                *a ^= b;
            }
        }
        out.extend_from_slice(&t);
        block += 1;
    }
    out.truncate(len);
    out
}

/// Check `key` against the LUKS2 digest in the header: a wrong key fails here, before any
/// device-mapper table exists.
pub fn verify_key(hdr: &[u8], key: &[u8]) -> Result<(), String> {
    let d = key_digest(hdr)?;
    let got = pbkdf2_sha256(key, &d.salt, d.iterations, d.digest.len());
    let diff = got.iter().zip(d.digest.iter()).fold(0u8, |acc, (a, b)| acc | (a ^ b));
    if diff == 0 {
        Ok(())
    } else {
        Err("key does not match the LUKS2 digest (wrong key?)".into())
    }
}

/// Keyslot 0 as the installer writes it (step 142): argon2id KDF, LUKS1 AF over sha256, raw
/// area encrypted with the slot key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keyslot {
    pub time: u32,
    pub memory_kib: u32,
    pub cpus: u32,
    pub salt: Vec<u8>,
    pub stripes: usize,
    /// Volume key length (what AF merge gives back).
    pub key_size: usize,
    pub area_offset: u64,
    pub area_size: u64,
    pub area_encryption: String,
    /// Slot key length (the argon2id output and the area cipher key).
    pub area_key_size: usize,
}

/// The argon2id keyslot that unlocks data segment 0 (the first one the digest lists).
pub fn keyslot(hdr: &[u8]) -> Result<Keyslot, String> {
    let json = header_json(hdr)?;
    let digests = json["digests"].as_object().ok_or("no digests in the LUKS2 header")?;
    let ids: Vec<String> = digests
        .values()
        .filter(|d| d["segments"].as_array().map_or(false, |s| s.iter().any(|x| x.as_str() == Some("0"))))
        .filter_map(|d| d["keyslots"].as_array().cloned())
        .flatten()
        .filter_map(|k| k.as_str().map(str::to_string))
        .collect();
    let ks = ids
        .iter()
        .find_map(|id| json["keyslots"].get(id.as_str()).filter(|k| k["kdf"]["type"].as_str() == Some("argon2id")))
        .ok_or("no argon2id keyslot for data segment 0")?;
    if ks["type"].as_str() != Some("luks2") || ks["af"]["type"].as_str() != Some("luks1") || ks["af"]["hash"].as_str() != Some("sha256") {
        return Err("keyslot is not luks2 / AF luks1 sha256".into());
    }
    if ks["area"]["type"].as_str() != Some("raw") {
        return Err("keyslot area is not raw".into());
    }
    let small = |v: &Value, what: &str, max: u64| -> Result<u64, String> {
        let n = num(v, what)?;
        if n == 0 || n > max {
            return Err(format!("bad {what} {n}"));
        }
        Ok(n)
    };
    let kdf = &ks["kdf"];
    let k = Keyslot {
        time: small(&kdf["time"], "argon2 time", 64)? as u32,
        memory_kib: small(&kdf["memory"], "argon2 memory", 4 << 20)? as u32,
        cpus: small(&kdf["cpus"], "argon2 cpus", 64)? as u32,
        salt: b64_decode(kdf["salt"].as_str().ok_or("keyslot has no salt")?)?,
        stripes: small(&ks["af"]["stripes"], "AF stripes", 64_000)? as usize,
        key_size: small(&ks["key_size"], "keyslot key_size", 128)? as usize,
        area_offset: num(&ks["area"]["offset"], "keyslot area offset")?,
        area_size: num(&ks["area"]["size"], "keyslot area size")?,
        area_encryption: ks["area"]["encryption"].as_str().ok_or("keyslot area has no encryption")?.to_string(),
        area_key_size: small(&ks["area"]["key_size"], "keyslot area key_size", 128)? as usize,
    };
    if k.salt.is_empty() || k.area_encryption.is_empty() || k.area_encryption.contains(char::is_whitespace) {
        return Err("bad keyslot salt or cipher".into());
    }
    if k.area_offset == 0 || k.area_offset % 512 != 0 || k.area_size % 512 != 0 {
        return Err("keyslot area is not sector aligned".into());
    }
    if (k.key_size * k.stripes) as u64 > k.area_size {
        return Err("AF material does not fit the keyslot area".into());
    }
    Ok(k)
}

impl Keyslot {
    /// Bytes of AF material to read from the decrypted area.
    pub fn material_len(&self) -> usize {
        self.key_size * self.stripes
    }

    /// dm-crypt table for the keyslot area (IV sectors counted from the start of the area,
    /// as cryptsetup and the installer do): (length in 512-byte sectors, params). The caller
    /// wipes the params.
    pub fn table(&self, dev: &str, slot_key: &[u8]) -> Result<(u64, String), String> {
        if slot_key.len() != self.area_key_size {
            return Err(format!("slot key is {} bytes, the keyslot wants {}", slot_key.len(), self.area_key_size));
        }
        let hex: String = slot_key.iter().map(|b| format!("{b:02x}")).collect();
        Ok((self.area_size / 512, format!("{} {hex} 0 {dev} {}", self.area_encryption, self.area_offset / 512)))
    }

    /// The slot key from the passphrase (argon2id v1.3, this keyslot's parameters).
    pub fn derive(&self, passphrase: &[u8]) -> Result<Vec<u8>, String> {
        argon2id(passphrase, &self.salt, self.time, self.memory_kib, self.cpus, self.area_key_size)
    }
}

/// argon2id v1.3 (`len` bytes). Used by the installer to write keyslot 0 and by PID 1 to
/// check the recovery passphrase.
pub fn argon2id(passphrase: &[u8], salt: &[u8], time: u32, memory_kib: u32, cpus: u32, len: usize) -> Result<Vec<u8>, String> {
    use argon2::{Algorithm, Argon2, Params, Version};
    let params = Params::new(memory_kib, time, cpus, Some(len)).map_err(|e| format!("argon2 params: {e}"))?;
    let mut out = vec![0u8; len];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(passphrase, salt, &mut out)
        .map_err(|e| format!("argon2id: {e}"))?;
    Ok(out)
}

/// LUKS1 AF diffusion: each 32-byte chunk i becomes sha256(be32(i) || chunk), truncated.
pub fn diffuse(block: &mut [u8]) {
    for (i, chunk) in block.chunks_mut(32).enumerate() {
        let mut h = Sha256::new();
        h.update((i as u32).to_be_bytes());
        h.update(&*chunk);
        let d = h.finalize();
        let n = chunk.len();
        chunk.copy_from_slice(&d[..n]);
    }
}

/// LUKS1 AF merge: the key back from `stripes` stripes of `key_len` bytes.
pub fn af_merge(material: &[u8], key_len: usize, stripes: usize) -> Result<Vec<u8>, String> {
    if material.len() < key_len * stripes || stripes < 2 {
        return Err("af_merge: short material".into());
    }
    let mut d = vec![0u8; key_len];
    for s in material[..key_len * (stripes - 1)].chunks(key_len) {
        for (a, b) in d.iter_mut().zip(s) {
            *a ^= b;
        }
        diffuse(&mut d);
    }
    let last = &material[key_len * (stripes - 1)..key_len * stripes];
    for (a, b) in d.iter_mut().zip(last) {
        *a ^= b;
    }
    Ok(d)
}

/// True when `start` (the first 2 KiB of a device) holds an ext4 superblock.
pub fn has_ext4_magic(start: &[u8]) -> bool {
    start.len() >= 1024 + 58 && start[1024 + 56] == 0x53 && start[1024 + 57] == 0xEF
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(json: &str) -> Vec<u8> {
        let mut h = vec![0u8; 16384];
        h[..6].copy_from_slice(MAGIC);
        h[6..8].copy_from_slice(&2u16.to_be_bytes());
        h[8..16].copy_from_slice(&16384u64.to_be_bytes());
        h[BIN_HEADER..BIN_HEADER + json.len()].copy_from_slice(json.as_bytes());
        h
    }

    const JSON: &str = r#"{"keyslots":{"0":{"type":"luks2","key_size":64}},
        "segments":{"0":{"type":"crypt","offset":"16777216","size":"dynamic","iv_tweak":"0",
        "encryption":"aes-xts-plain64","sector_size":512}},"digests":{},"config":{}}"#;

    #[test]
    fn parses_cryptsetup_style_header() {
        let h = header(JSON);
        assert_eq!(header_size(&h[..4096]).unwrap(), 16384);
        let s = parse(&h).unwrap();
        assert_eq!(
            s,
            Segment {
                offset: 16 << 20,
                size: None,
                iv_tweak: 0,
                encryption: "aes-xts-plain64".into(),
                sector_size: 512,
                key_size: 64
            }
        );
        let key = [0xabu8; 64];
        let (sectors, p) = s.table("/dev/vda4", 80 << 20, &key).unwrap();
        assert_eq!(sectors, (64u64 << 20) / 512);
        assert_eq!(p, format!("aes-xts-plain64 {} 0 /dev/vda4 32768", "ab".repeat(64)));
        assert!(s.table("/dev/vda4", 80 << 20, &key[..32]).is_err());
        assert!(s.table("/dev/vda4", 16 << 20, &key).is_err());
    }

    #[test]
    fn large_sectors_add_the_option() {
        let h = header(&JSON.replace("\"sector_size\":512", "\"sector_size\":4096"));
        let (_, p) = parse(&h).unwrap().table("/dev/vda4", 80 << 20, &[1u8; 64]).unwrap();
        assert!(p.ends_with(" 32768 1 sector_size:4096"));
    }

    #[test]
    fn rejects_bad_headers() {
        assert!(header_size(&[0u8; 4096]).is_err());
        let mut v1 = header(JSON);
        v1[6..8].copy_from_slice(&1u16.to_be_bytes());
        assert!(parse(&v1).is_err());
        assert!(parse(&header("{not json")).is_err());
        assert!(parse(&header(&JSON.replace("\"crypt\"", "\"linear\""))).is_err());
        assert!(parse(&header(&JSON.replace("\"key_size\":64", "\"x\":1"))).is_err());
    }

    // Made with python hashlib.pbkdf2_hmac('sha256', b"\xab" * 64, b"saltsalt" * 4, 1000, 32).
    const DIGEST_JSON: &str = r#"{"keyslots":{"0":{"type":"luks2","key_size":64}},
        "segments":{"0":{"type":"crypt","offset":"16777216","size":"dynamic","iv_tweak":"0",
        "encryption":"aes-xts-plain64","sector_size":512}},
        "digests":{"0":{"type":"pbkdf2","keyslots":["0"],"segments":["0"],"hash":"sha256",
        "iterations":1000,"salt":"c2FsdHNhbHRzYWx0c2FsdHNhbHRzYWx0c2FsdHNhbHQ=",
        "digest":"0MZkAr02zp2LA/WFQ5u1m+Nydos09ZFXHUIk/s746ro="}},"config":{}}"#;

    #[test]
    fn pbkdf2_matches_the_reference_vector() {
        let got = pbkdf2_sha256(&[0xab; 64], b"saltsaltsaltsaltsaltsaltsaltsalt", 1000, 32);
        let hex: String = got.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "d0c66402bd36ce9d8b03f585439bb59be372768b34f591571d4224fecef8eaba");
    }

    #[test]
    fn checks_the_key_against_the_digest() {
        let h = header(DIGEST_JSON);
        assert!(verify_key(&h, &[0xab; 64]).is_ok());
        assert!(verify_key(&h, &[0xac; 64]).is_err());
        assert!(verify_key(&header(JSON), &[0xab; 64]).is_err(), "no digest = no open");
        assert_eq!(b64_decode("aGk=").unwrap(), b"hi");
        assert!(b64_decode("a*b").is_err());
    }

    const SLOT_JSON: &str = r#"{"keyslots":{"0":{"type":"luks2","key_size":64,
        "af":{"type":"luks1","stripes":4000,"hash":"sha256"},
        "area":{"type":"raw","offset":"32768","size":"258048","encryption":"aes-xts-plain64","key_size":64},
        "kdf":{"type":"argon2id","time":4,"memory":65536,"cpus":1,"salt":"c2FsdHNhbHRzYWx0c2FsdHNhbHRzYWx0c2FsdHNhbHQ="}}},
        "segments":{"0":{"type":"crypt","offset":"16777216","size":"dynamic","iv_tweak":"0",
        "encryption":"aes-xts-plain64","sector_size":512}},
        "digests":{"0":{"type":"pbkdf2","keyslots":["0"],"segments":["0"],"hash":"sha256",
        "iterations":1000,"salt":"c2FsdHNhbHRzYWx0c2FsdHNhbHRzYWx0c2FsdHNhbHQ=",
        "digest":"0MZkAr02zp2LA/WFQ5u1m+Nydos09ZFXHUIk/s746ro="}},"config":{}}"#;

    #[test]
    fn reads_the_installer_keyslot() {
        let k = keyslot(&header(SLOT_JSON)).unwrap();
        assert_eq!((k.time, k.memory_kib, k.cpus, k.stripes, k.key_size), (4, 65536, 1, 4000, 64));
        assert_eq!(k.salt, b"saltsaltsaltsaltsaltsaltsaltsalt");
        assert_eq!(k.material_len(), 256_000);
        let (sectors, p) = k.table("/dev/nvme0n1p4", &[0xab; 64]).unwrap();
        assert_eq!(sectors, 258_048 / 512);
        assert_eq!(p, format!("aes-xts-plain64 {} 0 /dev/nvme0n1p4 64", "ab".repeat(64)));
        assert!(k.table("/dev/nvme0n1p4", &[0xab; 32]).is_err());
        // mkimage's pbkdf2 keyslot (dev images) is not a recovery keyslot.
        assert!(keyslot(&header(&SLOT_JSON.replace("argon2id", "pbkdf2"))).is_err());
        assert!(keyslot(&header(&SLOT_JSON.replace("\"size\":\"258048\"", "\"size\":\"4096\""))).is_err());
        assert!(keyslot(&header(DIGEST_JSON)).is_err(), "no kdf = no keyslot");
    }

    #[test]
    fn af_merge_inverts_a_known_split() {
        // Two stripes: s0 random, s1 = diffuse(s0) ^ key.
        let s0 = [0x11u8; 64];
        let key = [0x5au8; 64];
        let mut d = s0;
        diffuse(&mut d);
        let mut m = s0.to_vec();
        m.extend(d.iter().zip(key.iter()).map(|(a, b)| a ^ b));
        assert_eq!(af_merge(&m, 64, 2).unwrap(), key);
        assert!(af_merge(&m[..100], 64, 2).is_err());
    }

    #[test]
    fn ext4_magic() {
        let mut b = vec![0u8; 2048];
        assert!(!has_ext4_magic(&b));
        b[1080] = 0x53;
        b[1081] = 0xEF;
        assert!(has_ext4_magic(&b));
    }
}
