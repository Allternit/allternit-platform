//! Installer logic (plan step 142). Pure functions only, so the tests run on any host;
//! `main.rs` does the reads, writes and ioctls.
//!
//! What lives here:
//! - the target disk filter and the boot-disk refusal (never the live medium);
//! - the partition layout and the GPT bytes (same names and type GUIDs as mkimage.sh:
//!   `esp` EF00, `system-a`/`system-b`/`state` 8300) with CRC32;
//! - the boot state written on the new ESP;
//! - the LUKS2 header for the new state partition (one argon2id keyslot, one pbkdf2 digest,
//!   aes-xts-plain64, data at 16 MiB like mkimage.sh) and the LUKS1 anti-forensic splitter;
//! - the admission rule (authority, or the CI-only `allternit.install=auto` bypass);
//! - the authority request and the strict ALLOW check.

use allternit_init::luks;
use allternit_init::slot;
use allternit_init::verity::Slot;
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};

// --- target disks -------------------------------------------------------------------------

/// /sys/block entries that are never install targets: loop, RAM disks, zram, device-mapper
/// and optical drives.
pub fn listable(name: &str) -> bool {
    !(name.is_empty()
        || name.starts_with("loop")
        || name.starts_with("ram")
        || name.starts_with("zram")
        || name.starts_with("dm-")
        || name.starts_with("sr"))
}

/// What we know about a target before writing to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetFacts {
    pub name: String,
    pub removable: bool,
    /// A partition of it is mounted, or something (device-mapper) holds it or a partition.
    pub busy: bool,
}

/// Refuse the live medium, removable disks (unless allowed) and busy disks. An empty
/// `boot_disks` means the live medium could not be found: that is a refusal too, because we
/// could not prove the target is not it.
pub fn check_target(t: &TargetFacts, boot_disks: &[String], allow_removable: bool) -> Result<(), String> {
    if !listable(&t.name) {
        return Err(format!("{} is not a disk this installer writes (loop, ram, zram, dm or optical)", t.name));
    }
    if boot_disks.is_empty() {
        return Err("could not tell which disk is the running medium; refusing to write any disk".into());
    }
    if boot_disks.iter().any(|d| d == &t.name) {
        return Err(format!("{} is the disk this system is running from; refusing", t.name));
    }
    if t.removable && !allow_removable {
        return Err(format!("{} is removable; pass --allow-removable to install onto it", t.name));
    }
    if t.busy {
        return Err(format!("{} is in use (a partition is mounted or held); refusing", t.name));
    }
    Ok(())
}

/// The mount source (major, minor) of the last mount at `mountpoint` in /proc/self/mountinfo.
pub fn mountinfo_dev(text: &str, mountpoint: &str) -> Option<(u32, u32)> {
    let mut found = None;
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 5 || f[4] != mountpoint {
            continue;
        }
        found = parse_devnum(f[2]);
    }
    found
}

/// Every mounted (major, minor) in /proc/self/mountinfo.
pub fn mounted_devs(text: &str) -> Vec<(u32, u32)> {
    text.lines().filter_map(|l| l.split_whitespace().nth(2).and_then(parse_devnum)).collect()
}

/// "8:1" (also the format of a sysfs `dev` file) to (8, 1).
pub fn parse_devnum(s: &str) -> Option<(u32, u32)> {
    let (a, b) = s.trim().split_once(':')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// st_rdev to (major, minor), Linux encoding.
pub fn split_dev(dev: u64) -> (u32, u32) {
    let major = ((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff);
    let minor = (dev & 0xff) | ((dev >> 12) & !0xff);
    (major as u32, minor as u32)
}

/// `root=` on the kernel command line, when it names a /dev path.
pub fn cmdline_root(cmdline: &str) -> Option<&str> {
    cmdline.split_whitespace().find_map(|w| w.strip_prefix("root=")).filter(|p| p.starts_with("/dev/"))
}

/// `/dev/nvme0n1` -> `nvme0n1`. Partitions and other paths are refused by the caller (it
/// checks /sys/block/<name>).
pub fn disk_name(path: &str) -> Result<&str, String> {
    let name = path.strip_prefix("/dev/").ok_or_else(|| format!("{path} is not a /dev path"))?;
    if name.is_empty() || name.contains('/') {
        return Err(format!("{path} is not a whole-disk device"));
    }
    Ok(name)
}

/// One line of `allternit-install list`.
pub fn list_line(name: &str, bytes: u64, model: &str, removable: bool) -> String {
    let model = model.trim().replace('"', "'");
    format!("{name} size={bytes} model=\"{model}\" removable={}", removable as u8)
}

// --- layout and GPT -----------------------------------------------------------------------

pub const ESP_TYPE: &str = "C12A7328-F81F-11D2-BA4B-00A0C93EC93B"; // sgdisk ef00
pub const LINUX_TYPE: &str = "0FC63DAF-8483-4772-8E79-3D69D8477DE4"; // sgdisk 8300
/// GPT names in partition order (1..4); PID 1 finds the partitions by these names.
pub const PART_NAMES: [&str; 4] = ["esp", "system-a", "system-b", "state"];
/// Partition alignment (mkimage.sh starts at sector 2048 and sizes in MiB).
pub const ALIGN: u64 = 1 << 20;
/// 128 entries of 128 bytes.
pub const ENTRY_COUNT: usize = 128;
pub const ENTRY_SIZE: usize = 128;
pub const ENTRIES_BYTES: u64 = (ENTRY_COUNT * ENTRY_SIZE) as u64;
/// The state partition must hold the LUKS2 header area plus this much ext4.
pub const MIN_STATE_DATA: u64 = 256 << 20;

/// Text GUID to its on-disk bytes (first three fields little-endian).
pub fn guid_bytes(s: &str) -> Result<[u8; 16], String> {
    let hex: String = s.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 || s.len() != 36 {
        return Err(format!("bad GUID {s}"));
    }
    let mut raw = [0u8; 16];
    for (i, b) in raw.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).map_err(|_| format!("bad GUID {s}"))?;
    }
    let mut out = raw;
    out[0..4].copy_from_slice(&[raw[3], raw[2], raw[1], raw[0]]);
    out[4..6].copy_from_slice(&[raw[5], raw[4]]);
    out[6..8].copy_from_slice(&[raw[7], raw[6]]);
    Ok(out)
}

/// 16 random bytes to a version 4 GUID (on-disk byte order: the version is in byte 7).
pub fn random_guid(mut b: [u8; 16]) -> [u8; 16] {
    b[7] = (b[7] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    b
}

/// CRC-32 (IEEE 802.3, reflected, as GPT uses).
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    pub name: &'static str,
    pub type_guid: &'static str,
    pub first_lba: u64,
    /// Inclusive, as GPT stores it.
    pub last_lba: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// Logical sector size in bytes (512 or 4096).
    pub sector: u64,
    pub total_sectors: u64,
    pub parts: [Part; 4],
}

impl Layout {
    pub fn offset(&self, i: usize) -> u64 {
        self.parts[i].first_lba * self.sector
    }
    pub fn bytes(&self, i: usize) -> u64 {
        (self.parts[i].last_lba - self.parts[i].first_lba + 1) * self.sector
    }
    fn entries_sectors(&self) -> u64 {
        ENTRIES_BYTES / self.sector
    }
    pub fn first_usable(&self) -> u64 {
        2 + self.entries_sectors()
    }
    pub fn last_usable(&self) -> u64 {
        self.total_sectors - 2 - self.entries_sectors()
    }
}

fn align_up(v: u64, a: u64) -> u64 {
    v.div_ceil(a) * a
}

/// Lay out the target: ESP and both slots exactly the size of the running medium's
/// partitions (so the raw copies fit byte for byte), the state partition takes the rest.
/// Any size that does not fit or does not divide into sectors is an error.
pub fn plan_layout(disk_bytes: u64, sector: u64, esp: u64, sys_a: u64, sys_b: u64) -> Result<Layout, String> {
    if sector != 512 && sector != 4096 {
        return Err(format!("logical sector size {sector} is not 512 or 4096"));
    }
    if disk_bytes == 0 || disk_bytes % sector != 0 {
        return Err(format!("disk size {disk_bytes} is not a whole number of {sector}-byte sectors"));
    }
    for (name, b) in [("esp", esp), ("system-a", sys_a), ("system-b", sys_b)] {
        if b == 0 || b % sector != 0 {
            return Err(format!("source partition {name} is {b} bytes, not a whole number of {sector}-byte sectors"));
        }
    }
    let total = disk_bytes / sector;
    let es = ENTRIES_BYTES / sector;
    let align = ALIGN / sector;
    let need = ALIGN + align_up(esp, ALIGN) + align_up(sys_a, ALIGN) + align_up(sys_b, ALIGN) + LUKS_DATA_OFFSET + MIN_STATE_DATA + ALIGN;
    if disk_bytes < need {
        return Err(format!("target is {disk_bytes} bytes; this install needs at least {need}"));
    }
    let last_usable = total - 2 - es;
    let mut start = align.max(2 + es);
    let mut parts = [Part { name: "", type_guid: "", first_lba: 0, last_lba: 0 }; 4];
    for (i, b) in [esp, sys_a, sys_b].into_iter().enumerate() {
        let last = start + b / sector - 1;
        parts[i] = Part {
            name: PART_NAMES[i],
            type_guid: if i == 0 { ESP_TYPE } else { LINUX_TYPE },
            first_lba: start,
            last_lba: last,
        };
        start = align_up(last + 1, align);
    }
    // State: to the last aligned sector before the backup GPT.
    let end = (last_usable + 1) / align * align; // exclusive
    if end <= start || (end - start) * sector < LUKS_DATA_OFFSET + MIN_STATE_DATA {
        return Err(format!("target is {disk_bytes} bytes; no room for a state partition of at least {}", LUKS_DATA_OFFSET + MIN_STATE_DATA));
    }
    parts[3] = Part { name: PART_NAMES[3], type_guid: LINUX_TYPE, first_lba: start, last_lba: end - 1 };
    Ok(Layout { sector, total_sectors: total, parts })
}

/// The bytes of one GPT partition entry.
pub fn gpt_entry(p: &Part, unique: [u8; 16]) -> Result<[u8; ENTRY_SIZE], String> {
    let mut e = [0u8; ENTRY_SIZE];
    e[0..16].copy_from_slice(&guid_bytes(p.type_guid)?);
    e[16..32].copy_from_slice(&unique);
    e[32..40].copy_from_slice(&p.first_lba.to_le_bytes());
    e[40..48].copy_from_slice(&p.last_lba.to_le_bytes());
    // attributes 48..56 stay 0 (sgdisk sets none for these types)
    let units: Vec<u16> = p.name.encode_utf16().collect();
    if units.len() > 36 {
        return Err(format!("partition name {} is longer than 36 UTF-16 units", p.name));
    }
    for (i, u) in units.iter().enumerate() {
        e[56 + i * 2..58 + i * 2].copy_from_slice(&u.to_le_bytes());
    }
    Ok(e)
}

/// Decode the name of a GPT entry (for tests and the post-write check).
pub fn entry_name(e: &[u8]) -> String {
    let units: Vec<u16> = e[56..128].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|u| *u != 0).collect();
    String::from_utf16_lossy(&units)
}

/// The two regions to write: `primary` at byte 0 (protective MBR, header, entries) and
/// `backup` at `backup_offset` (entries, then the backup header in the last sector).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gpt {
    pub primary: Vec<u8>,
    pub backup: Vec<u8>,
    pub backup_offset: u64,
}

fn gpt_header(l: &Layout, current: u64, backup: u64, entries_lba: u64, disk: [u8; 16], entries_crc: u32) -> Vec<u8> {
    let mut h = vec![0u8; l.sector as usize];
    h[0..8].copy_from_slice(b"EFI PART");
    h[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
    h[12..16].copy_from_slice(&92u32.to_le_bytes());
    h[24..32].copy_from_slice(&current.to_le_bytes());
    h[32..40].copy_from_slice(&backup.to_le_bytes());
    h[40..48].copy_from_slice(&l.first_usable().to_le_bytes());
    h[48..56].copy_from_slice(&l.last_usable().to_le_bytes());
    h[56..72].copy_from_slice(&disk);
    h[72..80].copy_from_slice(&entries_lba.to_le_bytes());
    h[80..84].copy_from_slice(&(ENTRY_COUNT as u32).to_le_bytes());
    h[84..88].copy_from_slice(&(ENTRY_SIZE as u32).to_le_bytes());
    h[88..92].copy_from_slice(&entries_crc.to_le_bytes());
    let crc = crc32(&h[..92]);
    h[16..20].copy_from_slice(&crc.to_le_bytes());
    h
}

pub fn gpt(l: &Layout, disk: [u8; 16], uniques: [[u8; 16]; 4]) -> Result<Gpt, String> {
    let ss = l.sector as usize;
    let mut entries = vec![0u8; ENTRIES_BYTES as usize];
    for (i, p) in l.parts.iter().enumerate() {
        if p.first_lba < l.first_usable() || p.last_lba > l.last_usable() || p.last_lba < p.first_lba {
            return Err(format!("partition {} is outside the usable area", p.name));
        }
        entries[i * ENTRY_SIZE..(i + 1) * ENTRY_SIZE].copy_from_slice(&gpt_entry(p, uniques[i])?);
    }
    let ecrc = crc32(&entries);
    let last = l.total_sectors - 1;
    let backup_entries = last - l.entries_sectors();

    // Protective MBR: one 0xEE partition from LBA 1 over the disk (capped at 32 bits).
    let mut primary = vec![0u8; ss * 2 + entries.len()];
    let mbr = &mut primary[..ss];
    mbr[446 + 1..446 + 4].copy_from_slice(&[0x00, 0x02, 0x00]);
    mbr[446 + 4] = 0xee;
    mbr[446 + 5..446 + 8].copy_from_slice(&[0xff, 0xff, 0xff]);
    mbr[446 + 8..446 + 12].copy_from_slice(&1u32.to_le_bytes());
    let size = (l.total_sectors - 1).min(0xffff_ffff) as u32;
    mbr[446 + 12..446 + 16].copy_from_slice(&size.to_le_bytes());
    mbr[510] = 0x55;
    mbr[511] = 0xaa;
    primary[ss..ss * 2].copy_from_slice(&gpt_header(l, 1, last, 2, disk, ecrc));
    primary[ss * 2..].copy_from_slice(&entries);

    let mut backup = entries;
    backup.extend_from_slice(&gpt_header(l, last, 1, backup_entries, disk, ecrc));
    Ok(Gpt { primary, backup, backup_offset: backup_entries * l.sector })
}

/// A raw copy is only made between partitions of exactly the same size.
pub fn check_copy(name: &str, src_bytes: u64, dst_bytes: u64) -> Result<(), String> {
    if src_bytes != dst_bytes {
        return Err(format!("partition {name}: source is {src_bytes} bytes, target is {dst_bytes}; refusing to copy"));
    }
    if src_bytes == 0 {
        return Err(format!("partition {name} is empty"));
    }
    Ok(())
}

// --- boot state -----------------------------------------------------------------------------

/// The boot state on the new ESP: the slot that is running now, confirmed (it booted and
/// is running the installer), so the first boot from the disk uses it as is.
pub fn install_bootstate(running: Slot) -> String {
    slot::known_good(running).render()
}

// --- LUKS2 ----------------------------------------------------------------------------------

pub const KEY_BYTES: usize = 64;
pub const LUKS_HDR_SIZE: usize = 16384;
pub const KEYSLOTS_OFFSET: u64 = 2 * LUKS_HDR_SIZE as u64;
pub const LUKS_DATA_OFFSET: u64 = 16 << 20;
pub const STRIPES: usize = 4000;
/// AF material (64 * 4000 = 256000 bytes) rounded up to 4096.
pub const AREA_SIZE: u64 = ((KEY_BYTES * STRIPES) as u64).div_ceil(4096) * 4096;
pub const CIPHER: &str = "aes-xts-plain64";
pub const DIGEST_ITERATIONS: u32 = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KdfParams {
    pub time: u32,
    pub memory_kib: u32,
    pub cpus: u32,
}

/// argon2id memory: a quarter of the available RAM, between 64 MiB and 1 GiB (cryptsetup's
/// default ceiling), so the live system does not run out of memory.
pub fn kdf_memory_kib(avail_kib: u64) -> u32 {
    (avail_kib / 4).clamp(64 * 1024, 1024 * 1024) as u32
}

pub fn kdf_params(avail_kib: u64) -> KdfParams {
    KdfParams { time: 4, memory_kib: kdf_memory_kib(avail_kib), cpus: 1 }
}

/// The keyslot key from the passphrase (argon2id, v1.3, 64 bytes). Same function PID 1 uses
/// to check the recovery passphrase (step 146).
pub fn derive_slot_key(passphrase: &[u8], salt: &[u8], k: KdfParams) -> Result<Vec<u8>, String> {
    luks::argon2id(passphrase, salt, k.time, k.memory_kib, k.cpus, KEY_BYTES)
}

/// Standard base64 with padding (LUKS2 salts and digests).
pub fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    s
}

/// 16 random bytes to a v4 UUID string (big-endian text form, as cryptsetup prints it).
pub fn uuid_string(mut b: [u8; 16]) -> String {
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// Anti-forensic split of `key` into `stripes` stripes. `random` supplies the first
/// `stripes - 1` stripes (key.len() * (stripes - 1) bytes).
pub fn af_split(key: &[u8], stripes: usize, random: &[u8]) -> Result<Vec<u8>, String> {
    let n = key.len();
    if stripes < 2 || random.len() != n * (stripes - 1) {
        return Err("af_split: wrong amount of random material".into());
    }
    let mut out = Vec::with_capacity(n * stripes);
    let mut d = vec![0u8; n];
    for s in random.chunks(n) {
        out.extend_from_slice(s);
        for (a, b) in d.iter_mut().zip(s) {
            *a ^= b;
        }
        luks::diffuse(&mut d);
    }
    for (a, b) in d.iter_mut().zip(key) {
        *a ^= b;
    }
    out.extend_from_slice(&d);
    d.fill(0);
    Ok(out)
}

/// Inverse of `af_split` (the installer reads the keyslot back; PID 1 opens it for recovery).
pub use luks::af_merge;

/// Everything random or chosen in a new LUKS2 header. The volume key itself never goes in
/// the header: only its PBKDF2 digest.
pub struct Luks2Params<'a> {
    pub uuid: String,
    pub volume_key: &'a [u8],
    pub digest_salt: [u8; 32],
    pub digest_iterations: u32,
    pub kdf_salt: [u8; 32],
    pub kdf: KdfParams,
    /// Per-copy header salts (primary, secondary).
    pub hdr_salts: [[u8; 64]; 2],
}

/// The LUKS2 JSON metadata (one keyslot, one segment, one digest).
pub fn luks2_json(p: &Luks2Params) -> String {
    let digest = luks::pbkdf2_sha256(p.volume_key, &p.digest_salt, p.digest_iterations, 32);
    json!({
        "keyslots": {"0": {
            "type": "luks2",
            "key_size": KEY_BYTES,
            "af": {"type": "luks1", "stripes": STRIPES, "hash": "sha256"},
            "area": {"type": "raw", "offset": KEYSLOTS_OFFSET.to_string(), "size": AREA_SIZE.to_string(),
                     "encryption": CIPHER, "key_size": KEY_BYTES},
            "kdf": {"type": "argon2id", "time": p.kdf.time, "memory": p.kdf.memory_kib, "cpus": p.kdf.cpus,
                    "salt": b64(&p.kdf_salt)}
        }},
        "tokens": {},
        "segments": {"0": {"type": "crypt", "offset": LUKS_DATA_OFFSET.to_string(), "size": "dynamic",
                           "iv_tweak": "0", "encryption": CIPHER, "sector_size": 512}},
        "digests": {"0": {"type": "pbkdf2", "keyslots": ["0"], "segments": ["0"], "hash": "sha256",
                          "iterations": p.digest_iterations, "salt": b64(&p.digest_salt), "digest": b64(&digest)}},
        "config": {"json_size": (LUKS_HDR_SIZE - luks::BIN_HEADER).to_string(),
                   "keyslots_size": (LUKS_DATA_OFFSET - KEYSLOTS_OFFSET).to_string()}
    })
    .to_string()
}

fn luks2_copy(p: &Luks2Params, json: &str, secondary: bool) -> Result<Vec<u8>, String> {
    let area = LUKS_HDR_SIZE - luks::BIN_HEADER;
    if json.len() >= area {
        return Err("LUKS2 JSON does not fit the header".into());
    }
    let mut h = vec![0u8; LUKS_HDR_SIZE];
    h[0..6].copy_from_slice(if secondary { b"SKUL\xba\xbe" } else { luks::MAGIC });
    h[6..8].copy_from_slice(&2u16.to_be_bytes());
    h[8..16].copy_from_slice(&(LUKS_HDR_SIZE as u64).to_be_bytes());
    h[16..24].copy_from_slice(&1u64.to_be_bytes()); // seqid
    // label 24..72 empty
    h[72..78].copy_from_slice(b"sha256");
    h[104..168].copy_from_slice(&p.hdr_salts[secondary as usize]);
    let uuid = p.uuid.as_bytes();
    if uuid.len() >= 40 {
        return Err("LUKS2 uuid too long".into());
    }
    h[168..168 + uuid.len()].copy_from_slice(uuid);
    // subsystem 208..256 empty
    let off: u64 = if secondary { LUKS_HDR_SIZE as u64 } else { 0 };
    h[256..264].copy_from_slice(&off.to_be_bytes());
    h[luks::BIN_HEADER..luks::BIN_HEADER + json.len()].copy_from_slice(json.as_bytes());
    // Checksum: sha256 over the whole header (binary + JSON) with the csum field zeroed.
    let sum = Sha256::digest(&h);
    h[448..480].copy_from_slice(&sum);
    Ok(h)
}

/// Both header copies (primary at 0, secondary at 16 KiB): the first 32 KiB of the state
/// partition. The keyslot area (AF material encrypted with the argon2id key) follows at
/// `KEYSLOTS_OFFSET`; main.rs writes it through dm-crypt.
pub fn luks2_header(p: &Luks2Params) -> Result<Vec<u8>, String> {
    if p.volume_key.len() != KEY_BYTES {
        return Err(format!("volume key is {} bytes, want {KEY_BYTES}", p.volume_key.len()));
    }
    let json = luks2_json(p);
    let mut out = luks2_copy(p, &json, false)?;
    out.extend_from_slice(&luks2_copy(p, &json, true)?);
    Ok(out)
}

/// dm-crypt table for the keyslot area: `slot_key` over `dev` from KEYSLOTS_OFFSET, IV
/// sectors counted from the start of the area (iv offset 0), as cryptsetup does.
/// Returns (length in 512-byte sectors, params). The caller wipes the params.
pub fn keyslot_table(dev: &str, slot_key: &[u8]) -> (u64, String) {
    let hex: String = slot_key.iter().map(|b| format!("{b:02x}")).collect();
    (AREA_SIZE / 512, format!("{CIPHER} {hex} 0 {dev} {}", KEYSLOTS_OFFSET / 512))
}

// --- TPM sealing (step 146) -----------------------------------------------------------------

/// Where the sealed state key goes on the new ESP (shared with PID 1).
pub const STATE_TPM2: &str = allternit_init::tpm::BLOB_PATH;

/// What the installer did with the TPM, as one console line (never the key).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sealing {
    /// Sealed under PCR 7; `counter` = the NV rollback counter is in use.
    Sealed { counter: bool },
    /// No /dev/tpmrm0: the passphrase is the only way to open the state.
    NoTpm,
    /// A TPM is there but sealing failed: passphrase only.
    Failed(String),
}

pub fn sealing_line(s: &Sealing) -> String {
    match s {
        Sealing::Sealed { counter: true } => {
            format!("install: state key sealed to the TPM (PCR 7, {STATE_TPM2}, rollback counter on); passphrase kept for recovery")
        }
        Sealing::Sealed { counter: false } => {
            format!("install: state key sealed to the TPM (PCR 7, {STATE_TPM2}, no rollback counter); passphrase kept for recovery")
        }
        Sealing::NoTpm => "install: no TPM found: the state opens with the passphrase only (asked at every boot)".into(),
        Sealing::Failed(e) => format!("install: TPM sealing failed ({e}): the state opens with the passphrase only"),
    }
}

// --- admission ------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    /// Ask os/authority (class `irreversible`, human-only); only ALLOW proceeds.
    Authority,
    /// CI only: the kernel command line has both `allternit.install=auto` and `allternit.ci=1`.
    CiAuto,
}

pub fn admission(cmdline: &str) -> Result<Admission, String> {
    let has = |w: &str| cmdline.split_whitespace().any(|x| x == w);
    let auto = cmdline.split_whitespace().any(|x| x.starts_with("allternit.install="));
    match (auto, has("allternit.install=auto") && has("allternit.ci=1")) {
        (false, _) => Ok(Admission::Authority),
        (true, true) => Ok(Admission::CiAuto),
        (true, false) => Err("allternit.install= on the kernel command line is CI only (it needs allternit.install=auto and allternit.ci=1); refusing".into()),
    }
}

/// The framed `check` request (contract section 2.0) for the install.
/// The action an install is admitted for: `os.install:<bare disk name>` (D10). allternit-api binds
/// the person proof to the same string, and os/authority compares it byte for byte.
pub fn install_action(target: &str) -> String {
    format!("os.install:{target}")
}

/// The os/authority `admit` request (D10) for installing onto `target` (a bare disk name) with
/// the person proof PID 1 passed on `--person-proof-fd`.
pub fn authority_request(id: &str, target: &str, person_proof: &str) -> Value {
    json!({
        "v": 1, "id": id, "call": "admit",
        "caller": {"kind": "service", "principal": "allternit-install"},
        "body": {"action": install_action(target), "person_proof": person_proof}
    })
}

/// A person proof read from a file descriptor: one `osp1.` line, at most 512 bytes, nothing but
/// `[a-z0-9_.]`. Anything else is refused before the authority is asked.
pub fn parse_person_proof(buf: &[u8]) -> Result<String, String> {
    let p = trim_passphrase(buf);
    let ok = p.starts_with(b"osp1.")
        && p.len() <= 512
        && p.iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'.');
    if !ok {
        return Err("the person proof on --person-proof-fd is not an osp1 proof".into());
    }
    Ok(String::from_utf8_lossy(p).into_owned())
}

/// Only an `ok` reply for this request with decision exactly ALLOW admits the install.
pub fn authority_admits(resp: &Value, id: &str) -> Result<(), String> {
    if resp["ok"] != json!(true) || resp["id"] != json!(id) {
        let msg = resp.pointer("/error/message").and_then(Value::as_str).unwrap_or("error reply");
        return Err(format!("authority refused the install: {msg}"));
    }
    match resp.pointer("/body/decision").and_then(Value::as_str) {
        Some("ALLOW") => Ok(()),
        Some(d) => {
            let why = resp.pointer("/body/reason").and_then(Value::as_str).unwrap_or("");
            Err(format!("authority decision {d} for os.install ({why}); the install needs a fresh device passcode proof for this disk"))
        }
        None => Err("authority reply has no decision".into()),
    }
}

/// Strip one trailing newline (CRLF or LF) from a passphrase read from a file descriptor.
pub fn trim_passphrase(buf: &[u8]) -> &[u8] {
    let b = buf.strip_suffix(b"\n").unwrap_or(buf);
    b.strip_suffix(b"\r").unwrap_or(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    #[test]
    fn filters_disks() {
        for n in ["loop0", "ram1", "zram0", "dm-0", "sr0", ""] {
            assert!(!listable(n), "{n}");
        }
        for n in ["sda", "nvme0n1", "vdb", "mmcblk0"] {
            assert!(listable(n), "{n}");
        }
    }

    #[test]
    fn refuses_the_boot_disk() {
        let t = |name: &str, removable, busy| TargetFacts { name: name.into(), removable, busy };
        let boot = vec!["sda".to_string()];
        assert!(check_target(&t("sda", false, false), &boot, false).unwrap_err().contains("running from"));
        assert!(check_target(&t("sda", true, false), &boot, true).is_err());
        assert!(check_target(&t("nvme0n1", false, false), &boot, false).is_ok());
        assert!(check_target(&t("nvme0n1", false, false), &[], false).unwrap_err().contains("could not tell"));
        assert!(check_target(&t("sdb", true, false), &boot, false).unwrap_err().contains("removable"));
        assert!(check_target(&t("sdb", true, false), &boot, true).is_ok());
        assert!(check_target(&t("nvme0n1", false, true), &boot, false).unwrap_err().contains("in use"));
        assert!(check_target(&t("loop0", false, false), &boot, false).is_err());
    }

    #[test]
    fn finds_mounts_and_devices() {
        let mi = "22 1 0:21 / /proc rw - proc proc rw\n\
                  30 1 253:0 / / ro - ext4 /dev/mapper/system-a ro\n\
                  31 30 8:1 / /run/esp rw - vfat /dev/sda1 rw\n";
        assert_eq!(mountinfo_dev(mi, "/run/esp"), Some((8, 1)));
        assert_eq!(mountinfo_dev(mi, "/"), Some((253, 0)));
        assert_eq!(mountinfo_dev(mi, "/state"), None);
        assert!(mounted_devs(mi).contains(&(8, 1)));
        assert_eq!(parse_devnum("259:3\n"), Some((259, 3)));
        assert_eq!(parse_devnum("x"), None);
        // makedev(259, 3) and a large minor.
        assert_eq!(split_dev((259 << 8) | 3), (259, 3));
        let big = ((300u64 & 0xff) | ((300u64 & !0xff) << 12)) | (8u64 << 8);
        assert_eq!(split_dev(big), (8, 300));
        assert_eq!(cmdline_root("console=ttyS0 root=/dev/sda2 ro"), Some("/dev/sda2"));
        assert_eq!(cmdline_root("root=PARTUUID=x"), None);
        assert_eq!(disk_name("/dev/nvme0n1"), Ok("nvme0n1"));
        assert!(disk_name("nvme0n1").is_err());
        assert!(disk_name("/dev/mapper/x").is_err());
        assert_eq!(list_line("sda", 512, " QEMU \"HD\" ", true), "sda size=512 model=\"QEMU 'HD'\" removable=1");
    }

    #[test]
    fn crc32_reference() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn guid_encoding() {
        assert_eq!(
            guid_bytes(ESP_TYPE).unwrap(),
            [0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b]
        );
        assert_eq!(
            guid_bytes(LINUX_TYPE).unwrap(),
            [0xaf, 0x3d, 0xc6, 0x0f, 0x83, 0x84, 0x72, 0x47, 0x8e, 0x79, 0x3d, 0x69, 0xd8, 0x47, 0x7d, 0xe4]
        );
        assert!(guid_bytes("not-a-guid").is_err());
        let g = random_guid([0xff; 16]);
        assert_eq!(g[7] >> 4, 4);
        assert_eq!(g[8] >> 6, 2);
    }

    #[test]
    fn layout_sizes() {
        let (esp, slot) = (64 * MIB, 300 * MIB);
        let disk = 4096 * MIB;
        let l = plan_layout(disk, 512, esp, slot, slot).unwrap();
        assert_eq!(l.parts.map(|p| p.name), PART_NAMES);
        assert_eq!(l.offset(0), MIB);
        assert_eq!(l.bytes(0), esp);
        assert_eq!(l.offset(1), MIB + esp);
        assert_eq!(l.bytes(1), slot);
        assert_eq!(l.bytes(2), slot);
        assert_eq!(l.offset(3), MIB + esp + 2 * slot);
        assert_eq!(l.offset(3) % ALIGN, 0);
        assert!(l.parts[3].last_lba <= l.last_usable());
        assert_eq!((l.parts[3].last_lba + 1) * 512 % ALIGN, 0);
        // An odd-sized slot still starts the next partition aligned.
        let l = plan_layout(disk, 512, esp, slot + 512, slot).unwrap();
        assert_eq!(l.bytes(1), slot + 512);
        assert_eq!(l.offset(2) % ALIGN, 0);
        // 4K sectors.
        let l = plan_layout(disk, 4096, esp, slot, slot).unwrap();
        assert_eq!(l.first_usable(), 6);
        assert_eq!(l.bytes(1), slot);
    }

    #[test]
    fn layout_fails_closed() {
        let (esp, slot) = (64 * MIB, 300 * MIB);
        assert!(plan_layout(600 * MIB, 512, esp, slot, slot).unwrap_err().contains("at least"));
        assert!(plan_layout(4096 * MIB, 520, esp, slot, slot).is_err());
        assert!(plan_layout(4096 * MIB + 1, 512, esp, slot, slot).is_err());
        assert!(plan_layout(4096 * MIB, 4096, esp, slot + 512, slot).is_err());
        assert!(plan_layout(4096 * MIB, 512, 0, slot, slot).is_err());
        assert!(check_copy("system-a", slot, slot).is_ok());
        assert!(check_copy("system-a", slot, slot - 512).is_err());
        assert!(check_copy("system-a", slot + 512, slot).is_err());
        assert!(check_copy("esp", 0, 0).is_err());
    }

    #[test]
    fn gpt_bytes() {
        let l = plan_layout(4096 * MIB, 512, 64 * MIB, 300 * MIB, 300 * MIB).unwrap();
        let uniques = [[1u8; 16], [2u8; 16], [3u8; 16], [4u8; 16]];
        let g = gpt(&l, [9u8; 16], uniques).unwrap();
        // Protective MBR.
        assert_eq!(&g.primary[510..512], &[0x55, 0xaa]);
        assert_eq!(g.primary[446 + 4], 0xee);
        // Primary header.
        let h = &g.primary[512..1024];
        assert_eq!(&h[0..8], b"EFI PART");
        let mut zeroed = h[..92].to_vec();
        zeroed[16..20].fill(0);
        assert_eq!(u32::from_le_bytes(h[16..20].try_into().unwrap()), crc32(&zeroed));
        let entries = &g.primary[1024..1024 + ENTRIES_BYTES as usize];
        assert_eq!(u32::from_le_bytes(h[88..92].try_into().unwrap()), crc32(entries));
        assert_eq!(u64::from_le_bytes(h[32..40].try_into().unwrap()), l.total_sectors - 1);
        // Entries: names, types, ranges, unique GUIDs.
        for (i, p) in l.parts.iter().enumerate() {
            let e = &entries[i * ENTRY_SIZE..(i + 1) * ENTRY_SIZE];
            assert_eq!(entry_name(e), PART_NAMES[i]);
            assert_eq!(&e[0..16], &guid_bytes(if i == 0 { ESP_TYPE } else { LINUX_TYPE }).unwrap());
            assert_eq!(&e[16..32], &uniques[i]);
            assert_eq!(u64::from_le_bytes(e[32..40].try_into().unwrap()), p.first_lba);
            assert_eq!(u64::from_le_bytes(e[40..48].try_into().unwrap()), p.last_lba);
        }
        assert!(entries[4 * ENTRY_SIZE..].iter().all(|b| *b == 0));
        // Backup: same entries, header in the last sector pointing back at LBA 1.
        assert_eq!(g.backup_offset + g.backup.len() as u64, l.total_sectors * 512);
        assert_eq!(&g.backup[..ENTRIES_BYTES as usize], entries);
        let bh = &g.backup[ENTRIES_BYTES as usize..];
        assert_eq!(u64::from_le_bytes(bh[24..32].try_into().unwrap()), l.total_sectors - 1);
        assert_eq!(u64::from_le_bytes(bh[32..40].try_into().unwrap()), 1);
        assert_eq!(u64::from_le_bytes(bh[72..80].try_into().unwrap()) * 512, g.backup_offset);
        let mut zeroed = bh[..92].to_vec();
        zeroed[16..20].fill(0);
        assert_eq!(u32::from_le_bytes(bh[16..20].try_into().unwrap()), crc32(&zeroed));
    }

    #[test]
    fn bootstate_content() {
        let text = install_bootstate(Slot::A);
        assert!(text.contains("\nactive=a\ntries=0\nconfirmed=1\n"), "{text}");
        assert_eq!(slot::BootState::parse(&text).unwrap(), slot::known_good(Slot::A));
        assert!(install_bootstate(Slot::B).contains("active=b"));
    }

    fn params(key: &[u8]) -> Luks2Params<'_> {
        Luks2Params {
            uuid: uuid_string([7u8; 16]),
            volume_key: key,
            digest_salt: [3u8; 32],
            digest_iterations: 1000,
            kdf_salt: [4u8; 32],
            kdf: KdfParams { time: 4, memory_kib: 65536, cpus: 1 },
            hdr_salts: [[5u8; 64], [6u8; 64]],
        }
    }

    #[test]
    fn luks2_header_reads_back_with_init() {
        let key = [0x5au8; KEY_BYTES];
        let h = luks2_header(&params(&key)).unwrap();
        assert_eq!(h.len(), 2 * LUKS_HDR_SIZE);
        let primary = &h[..LUKS_HDR_SIZE];
        assert_eq!(luks::header_size(primary).unwrap(), LUKS_HDR_SIZE as u64);
        let seg = luks::parse(primary).unwrap();
        assert_eq!(seg.offset, LUKS_DATA_OFFSET);
        assert_eq!(seg.encryption, CIPHER);
        assert_eq!(seg.key_size, KEY_BYTES);
        assert_eq!(seg.size, None);
        assert!(luks::verify_key(primary, &key).is_ok());
        assert!(luks::verify_key(primary, &[0x5bu8; KEY_BYTES]).is_err());
        // The key itself is not in the header.
        assert!(!h.windows(KEY_BYTES).any(|w| w == &key[..]));
        // Checksums over each copy with the csum field zeroed.
        for (i, copy) in h.chunks(LUKS_HDR_SIZE).enumerate() {
            let mut z = copy.to_vec();
            z[448..512].fill(0);
            assert_eq!(&copy[448..480], Sha256::digest(&z).as_slice(), "copy {i}");
            assert_eq!(&copy[72..78], b"sha256");
        }
        let s = &h[LUKS_HDR_SIZE..];
        assert_eq!(&s[..6], b"SKUL\xba\xbe");
        assert_eq!(u64::from_be_bytes(s[256..264].try_into().unwrap()), LUKS_HDR_SIZE as u64);
        assert_eq!(&primary[168..204], uuid_string([7u8; 16]).as_bytes());
        // JSON: keyslot area inside the keyslots area, argon2id KDF.
        let end = primary[4096..].iter().position(|b| *b == 0).unwrap();
        let j: Value = serde_json::from_slice(&primary[4096..4096 + end]).unwrap();
        assert_eq!(j["keyslots"]["0"]["kdf"]["type"], "argon2id");
        assert_eq!(j["keyslots"]["0"]["area"]["size"], AREA_SIZE.to_string());
        assert!(KEYSLOTS_OFFSET + AREA_SIZE <= LUKS_DATA_OFFSET);
        assert_eq!(j["config"]["keyslots_size"], (LUKS_DATA_OFFSET - KEYSLOTS_OFFSET).to_string());
        // PID 1's recovery path (step 146) reads the same keyslot and maps the same area.
        let ks = luks::keyslot(primary).unwrap();
        assert_eq!((ks.time, ks.memory_kib, ks.cpus), (4, 65536, 1));
        assert_eq!(ks.salt, [4u8; 32]);
        assert_eq!((ks.stripes, ks.key_size, ks.area_key_size), (STRIPES, KEY_BYTES, KEY_BYTES));
        assert_eq!((ks.area_offset, ks.area_size), (KEYSLOTS_OFFSET, AREA_SIZE));
        assert_eq!(ks.table("/dev/nvme0n1p4", &[0xab; KEY_BYTES]).unwrap(), keyslot_table("/dev/nvme0n1p4", &[0xab; KEY_BYTES]));
        assert!(luks2_header(&params(&key[..32])).is_err());
    }

    #[test]
    fn af_split_round_trip() {
        let key: Vec<u8> = (0..KEY_BYTES as u8).collect();
        let random: Vec<u8> = (0..KEY_BYTES * (STRIPES - 1)).map(|i| (i * 7 % 251) as u8).collect();
        let m = af_split(&key, STRIPES, &random).unwrap();
        assert_eq!(m.len(), KEY_BYTES * STRIPES);
        assert!(m.len() as u64 <= AREA_SIZE);
        assert_eq!(af_merge(&m, KEY_BYTES, STRIPES).unwrap(), key);
        let mut bad = m.clone();
        bad[0] ^= 1;
        assert_ne!(af_merge(&bad, KEY_BYTES, STRIPES).unwrap(), key);
        assert!(af_split(&key, STRIPES, &random[1..]).is_err());
    }

    #[test]
    fn keyslot_kdf_and_table() {
        let k = KdfParams { time: 1, memory_kib: 64, cpus: 1 };
        let a = derive_slot_key(b"passphrase", &[1u8; 32], k).unwrap();
        assert_eq!(a.len(), KEY_BYTES);
        assert_eq!(a, derive_slot_key(b"passphrase", &[1u8; 32], k).unwrap());
        assert_ne!(a, derive_slot_key(b"passphrasf", &[1u8; 32], k).unwrap());
        assert_ne!(a, derive_slot_key(b"passphrase", &[2u8; 32], k).unwrap());
        assert_eq!(kdf_memory_kib(0), 64 * 1024);
        assert_eq!(kdf_memory_kib(1024 * 1024), 256 * 1024);
        assert_eq!(kdf_memory_kib(64 * 1024 * 1024), 1024 * 1024);
        let (sectors, p) = keyslot_table("/dev/nvme0n1p4", &[0xab; KEY_BYTES]);
        assert_eq!(sectors, AREA_SIZE / 512);
        assert_eq!(p, format!("aes-xts-plain64 {} 0 /dev/nvme0n1p4 64", "ab".repeat(KEY_BYTES)));
    }

    #[test]
    fn base64_matches_init_decoder() {
        assert_eq!(b64(b"hi"), "aGk=");
        assert_eq!(b64(b"abc"), "YWJj");
        assert_eq!(b64(b"a"), "YQ==");
        let data: Vec<u8> = (0..=255).collect();
        assert_eq!(luks::b64_decode(&b64(&data)).unwrap(), data);
        assert_eq!(uuid_string([0u8; 16]), "00000000-0000-4000-8000-000000000000");
    }

    #[test]
    fn admission_rules() {
        assert_eq!(admission("console=ttyS0 allternit.slot=a"), Ok(Admission::Authority));
        assert_eq!(admission("allternit.install=auto allternit.ci=1"), Ok(Admission::CiAuto));
        assert!(admission("allternit.install=auto").is_err());
        assert!(admission("allternit.install=auto allternit.ci=0").is_err());
        assert!(admission("allternit.install=yes allternit.ci=1").is_err());
    }

    #[test]
    fn authority_only_allow_admits() {
        let req = authority_request("install-1", "nvme0n1", "osp1.x");
        assert_eq!(req["call"], "admit");
        assert_eq!(req["body"]["action"], "os.install:nvme0n1", "bare disk name, never /dev/");
        assert_eq!(req["body"]["person_proof"], "osp1.x");
        assert!(parse_person_proof(b"osp1.acct_0123456789abcdef.1.2.ab.cd\n").is_ok());
        assert!(parse_person_proof(b"v1.1.ab").is_err());
        assert!(parse_person_proof(b"osp1.a b").is_err());
        assert!(parse_person_proof(b"").is_err());
        let ok = |d: &str| json!({"v":1,"id":"install-1","ok":true,"body":{"decision":d,"reason":"r"}});
        assert!(authority_admits(&ok("ALLOW"), "install-1").is_ok());
        for d in ["DENY", "ASK", "ALLOW_WITH_LIMITS"] {
            assert!(authority_admits(&ok(d), "install-1").is_err(), "{d}");
        }
        assert!(authority_admits(&ok("ALLOW"), "other").is_err());
        let err = json!({"v":1,"id":"install-1","ok":false,"error":{"code":"kernel_unavailable","message":"m"}});
        assert!(authority_admits(&err, "install-1").is_err());
        assert!(authority_admits(&json!({"ok":true,"id":"install-1","body":{}}), "install-1").is_err());
    }

    #[test]
    fn sealing_lines_say_what_opens_the_state() {
        assert!(sealing_line(&Sealing::Sealed { counter: true }).contains("allternit/state.tpm2"));
        assert!(sealing_line(&Sealing::NoTpm).contains("passphrase only"));
        assert!(sealing_line(&Sealing::Failed("tpm rc 0x9a2".into())).contains("passphrase only"));
    }

    #[test]
    fn passphrase_newline() {
        assert_eq!(trim_passphrase(b"secret\n"), b"secret");
        assert_eq!(trim_passphrase(b"secret\r\n"), b"secret");
        assert_eq!(trim_passphrase(b"secret"), b"secret");
        assert_eq!(trim_passphrase(b"sec\nret\n"), b"sec\nret");
    }
}
