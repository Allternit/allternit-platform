//! TPM 2.0 sealing of the state volume key (plan step 146). Hand-encoded TPM2 commands over
//! `/dev/tpmrm0` (the kernel resource manager), no TSS library: std + the TPM 2.0 Part 3
//! command layouts, so PID 1 and the installer stay musl-static.
//!
//! What it does:
//! - CreatePrimary: the storage root key (SRK) under the owner hierarchy, recreated every time
//!   from the same template (ECC NIST P-256, AES-128-CFB, restricted decrypt; the systemd /
//!   TCG provisioning SRK shape with empty `unique`), so nothing is kept in the TPM;
//! - a trial policy session + PolicyPCR(PCR 7, sha256) + PolicyGetDigest for the policy;
//! - Create a sealed keyedhash object (fixedTPM, fixedParent, noDA, no userWithAuth: only the
//!   policy can unseal it) holding volume key || NV counter base;
//! - at boot: Load, a real policy session + PolicyPCR, Unseal;
//! - an NV counter index (NV_DefineSpace / NV_Increment / NV_Read) whose value minus the sealed
//!   base is the rollback floor for the installed version (enforced by the updater, step 148).
//!
//! The sealed blob (public + private parts, not secret: only this TPM with this PCR 7 can
//! unseal it) lives on the ESP at `allternit/state.tpm2`; see `Blob`.
//! Secrets (the volume key, unsealed data) are wiped from command and response buffers; no
//! function here prints anything.

use sha2::{Digest as _, Sha256};

pub const DEVICE: &str = "/dev/tpmrm0";
/// The sealed blob, relative to the ESP mount.
pub const BLOB_PATH: &str = "allternit/state.tpm2";
/// The PCR the policy binds to: Secure Boot state (PK/KEK/db/dbx and the boot authority).
pub const PCR: u32 = 7;
/// Owner-range NV index for the rollback counter (TCG handle registry: 0x01000000-0x013FFFFF).
pub const NV_INDEX: u32 = 0x013A_7E01;
/// Sealed data base value when no NV counter could be made (owner auth set, NV full).
pub const NO_COUNTER: u64 = u64::MAX;

// TPM_ST / TPM_CC / TPM_RH / TPM_ALG constants (TPM 2.0 Part 2).
pub const ST_NO_SESSIONS: u16 = 0x8001;
pub const ST_SESSIONS: u16 = 0x8002;
pub const CC_NV_DEFINE_SPACE: u32 = 0x0000_012A;
pub const CC_CREATE_PRIMARY: u32 = 0x0000_0131;
pub const CC_NV_INCREMENT: u32 = 0x0000_0134;
pub const CC_NV_READ: u32 = 0x0000_014E;
pub const CC_CREATE: u32 = 0x0000_0153;
pub const CC_LOAD: u32 = 0x0000_0157;
pub const CC_UNSEAL: u32 = 0x0000_015E;
pub const CC_FLUSH_CONTEXT: u32 = 0x0000_0165;
pub const CC_START_AUTH_SESSION: u32 = 0x0000_0176;
pub const CC_POLICY_PCR: u32 = 0x0000_017F;
pub const CC_POLICY_GET_DIGEST: u32 = 0x0000_0189;
pub const RH_OWNER: u32 = 0x4000_0001;
pub const RH_NULL: u32 = 0x4000_0007;
pub const RS_PW: u32 = 0x4000_0009;
pub const ALG_AES: u16 = 0x0006;
pub const ALG_KEYEDHASH: u16 = 0x0008;
pub const ALG_SHA256: u16 = 0x000B;
pub const ALG_NULL: u16 = 0x0010;
pub const ALG_ECC: u16 = 0x0023;
pub const ALG_CFB: u16 = 0x0043;
pub const ECC_NIST_P256: u16 = 0x0003;
pub const SE_POLICY: u8 = 0x01;
pub const SE_TRIAL: u8 = 0x03;

// TPMA_OBJECT bits.
const FIXED_TPM: u32 = 1 << 1;
const FIXED_PARENT: u32 = 1 << 4;
const SENSITIVE_DATA_ORIGIN: u32 = 1 << 5;
const USER_WITH_AUTH: u32 = 1 << 6;
const NO_DA: u32 = 1 << 10;
const RESTRICTED: u32 = 1 << 16;
const DECRYPT: u32 = 1 << 17;
/// SRK: fixedTPM | fixedParent | sensitiveDataOrigin | userWithAuth | noDA | restricted | decrypt.
pub const SRK_ATTRS: u32 = FIXED_TPM | FIXED_PARENT | SENSITIVE_DATA_ORIGIN | USER_WITH_AUTH | NO_DA | RESTRICTED | DECRYPT;
/// Sealed object: fixedTPM | fixedParent | noDA. No userWithAuth, so only the policy unseals.
pub const SEAL_ATTRS: u32 = FIXED_TPM | FIXED_PARENT | NO_DA;

// TPMA_NV bits: counter, written/read with the index auth (empty) or owner auth, no DA.
const NV_OWNERWRITE: u32 = 1 << 1;
const NV_AUTHWRITE: u32 = 1 << 2;
const NV_TPM_NT_COUNTER: u32 = 1 << 4;
const NV_OWNERREAD: u32 = 1 << 17;
const NV_AUTHREAD: u32 = 1 << 18;
const NV_NO_DA: u32 = 1 << 25;
pub const NV_COUNTER_ATTRS: u32 = NV_OWNERWRITE | NV_AUTHWRITE | NV_TPM_NT_COUNTER | NV_OWNERREAD | NV_AUTHREAD | NV_NO_DA;

// Response codes we act on (format-1 codes carry handle/session/parameter bits).
const RC_FMT1: u32 = 0x080;
const RC_POLICY_FAIL: u32 = 0x01D; // format 1
const RC_NV_UNINITIALIZED: u32 = 0x14A;
const RC_NV_DEFINED: u32 = 0x14C;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Open/read/write of the device failed.
    Io(String),
    /// The TPM answered with a non-zero response code.
    Rc(u32),
    /// The response did not parse.
    Malformed(&'static str),
}

impl Error {
    /// TPM_RC_POLICY_FAIL (from any session): the PCR 7 value is not the sealed one.
    pub fn is_policy_fail(&self) -> bool {
        matches!(self, Error::Rc(rc) if rc & RC_FMT1 != 0 && rc & 0x3F == RC_POLICY_FAIL)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "tpm i/o: {e}"),
            Error::Rc(rc) => write!(f, "tpm rc 0x{rc:03x}"),
            Error::Malformed(w) => write!(f, "tpm response: {w}"),
        }
    }
}

/// Sends one command and returns the whole response.
pub trait Transport {
    fn transact(&mut self, cmd: &[u8]) -> Result<Vec<u8>, Error>;
}

/// `/dev/tpmrm0`: one write of the command, one read of the response.
pub struct Device(std::fs::File);

impl Device {
    pub fn open() -> Result<Device, Error> {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(DEVICE)
            .map(Device)
            .map_err(|e| Error::Io(format!("open {DEVICE}: {e}")))
    }
}

impl Transport for Device {
    fn transact(&mut self, cmd: &[u8]) -> Result<Vec<u8>, Error> {
        use std::io::{Read, Write};
        self.0.write_all(cmd).map_err(|e| Error::Io(format!("write: {e}")))?;
        let mut buf = vec![0u8; 4096];
        let n = loop {
            match self.0.read(&mut buf) {
                Ok(n) => break n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(Error::Io(format!("read: {e}"))),
            }
        };
        buf.truncate(n);
        Ok(buf)
    }
}

// --- encoding ---------------------------------------------------------------------------

fn put16(b: &mut Vec<u8>, v: u16) {
    b.extend_from_slice(&v.to_be_bytes());
}
fn put32(b: &mut Vec<u8>, v: u32) {
    b.extend_from_slice(&v.to_be_bytes());
}
/// A TPM2B: u16 size, then the bytes.
fn put2b(b: &mut Vec<u8>, data: &[u8]) {
    put16(b, data.len() as u16);
    b.extend_from_slice(data);
}

/// TPML_PCR_SELECTION with one sha256 bank selecting `pcrs` (3-byte bitmap, PCR 0..23).
pub fn pcr_selection(pcrs: &[u32]) -> Vec<u8> {
    let mut map = [0u8; 3];
    for &p in pcrs {
        if p < 24 {
            map[(p / 8) as usize] |= 1 << (p % 8);
        }
    }
    let mut b = Vec::with_capacity(10);
    put32(&mut b, 1);
    put16(&mut b, ALG_SHA256);
    b.push(3);
    b.extend_from_slice(&map);
    b
}

/// TPMS_AUTH_COMMAND area (with its u32 size) for one session with empty nonce and hmac:
/// the password session (`RS_PW`, empty password) or a policy session.
pub fn auth_area(session: u32) -> Vec<u8> {
    let mut b = Vec::with_capacity(13);
    put32(&mut b, 9);
    put32(&mut b, session);
    put16(&mut b, 0); // nonceCaller
    b.push(0); // sessionAttributes: continueSession clear (a policy session ends with the command)
    put16(&mut b, 0); // hmac / password
    b
}

/// A whole command: header, handles, optional auth area, parameters.
pub fn command(code: u32, handles: &[u32], auth: Option<&[u8]>, params: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(10 + handles.len() * 4 + auth.map_or(0, |a| a.len()) + params.len());
    put16(&mut b, if auth.is_some() { ST_SESSIONS } else { ST_NO_SESSIONS });
    put32(&mut b, 0); // size, patched below
    put32(&mut b, code);
    for &h in handles {
        put32(&mut b, h);
    }
    if let Some(a) = auth {
        b.extend_from_slice(a);
    }
    b.extend_from_slice(params);
    let n = b.len() as u32;
    b[2..6].copy_from_slice(&n.to_be_bytes());
    b
}

/// TPMT_PUBLIC of the SRK (ECC P-256 storage key), as a TPM2B_PUBLIC.
pub fn srk_public() -> Vec<u8> {
    let mut t = Vec::with_capacity(26);
    put16(&mut t, ALG_ECC);
    put16(&mut t, ALG_SHA256);
    put32(&mut t, SRK_ATTRS);
    put16(&mut t, 0); // authPolicy
    put16(&mut t, ALG_AES); // symmetric
    put16(&mut t, 128);
    put16(&mut t, ALG_CFB);
    put16(&mut t, ALG_NULL); // scheme
    put16(&mut t, ECC_NIST_P256);
    put16(&mut t, ALG_NULL); // kdf
    put16(&mut t, 0); // unique.x
    put16(&mut t, 0); // unique.y
    let mut b = Vec::with_capacity(28);
    put2b(&mut b, &t);
    b
}

/// TPMT_PUBLIC of the sealed keyedhash object under `policy`, as a TPM2B_PUBLIC.
pub fn seal_public(policy: &[u8]) -> Vec<u8> {
    let mut t = Vec::with_capacity(46);
    put16(&mut t, ALG_KEYEDHASH);
    put16(&mut t, ALG_SHA256);
    put32(&mut t, SEAL_ATTRS);
    put2b(&mut t, policy);
    put16(&mut t, ALG_NULL); // keyedhash scheme
    put16(&mut t, 0); // unique
    let mut b = Vec::with_capacity(48);
    put2b(&mut b, &t);
    b
}

/// TPM2B_SENSITIVE_CREATE with empty userAuth and `data`.
fn sensitive_create(data: &[u8]) -> Vec<u8> {
    let mut s = Vec::with_capacity(4 + data.len());
    put16(&mut s, 0);
    put2b(&mut s, data);
    let mut b = Vec::with_capacity(2 + s.len());
    put2b(&mut b, &s);
    s.fill(0);
    b
}

pub fn create_primary_cmd() -> Vec<u8> {
    let mut p = sensitive_create(&[]);
    p.extend_from_slice(&srk_public());
    put16(&mut p, 0); // outsideInfo
    put32(&mut p, 0); // creationPCR: none
    command(CC_CREATE_PRIMARY, &[RH_OWNER], Some(&auth_area(RS_PW)), &p)
}

pub fn start_auth_session_cmd(kind: u8, nonce: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(40);
    put2b(&mut p, nonce);
    put16(&mut p, 0); // encryptedSalt
    p.push(kind);
    put16(&mut p, ALG_NULL); // symmetric
    put16(&mut p, ALG_SHA256); // authHash
    command(CC_START_AUTH_SESSION, &[RH_NULL, RH_NULL], None, &p)
}

/// PolicyPCR with an empty pcrDigest: the TPM uses the current PCR values.
pub fn policy_pcr_cmd(session: u32, pcrs: &[u32]) -> Vec<u8> {
    let mut p = Vec::with_capacity(12);
    put16(&mut p, 0);
    p.extend_from_slice(&pcr_selection(pcrs));
    command(CC_POLICY_PCR, &[session], None, &p)
}

pub fn policy_get_digest_cmd(session: u32) -> Vec<u8> {
    command(CC_POLICY_GET_DIGEST, &[session], None, &[])
}

/// Create the sealed object. The returned buffer holds `data`: the caller wipes it.
pub fn create_sealed_cmd(parent: u32, policy: &[u8], data: &[u8]) -> Vec<u8> {
    let mut p = sensitive_create(data);
    p.extend_from_slice(&seal_public(policy));
    put16(&mut p, 0); // outsideInfo
    put32(&mut p, 0); // creationPCR
    let c = command(CC_CREATE, &[parent], Some(&auth_area(RS_PW)), &p);
    p.fill(0);
    c
}

/// `private` and `public` are the TPM2B blobs exactly as Create returned them.
pub fn load_cmd(parent: u32, private: &[u8], public: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(private.len() + public.len());
    p.extend_from_slice(private);
    p.extend_from_slice(public);
    command(CC_LOAD, &[parent], Some(&auth_area(RS_PW)), &p)
}

pub fn unseal_cmd(item: u32, policy_session: u32) -> Vec<u8> {
    command(CC_UNSEAL, &[item], Some(&auth_area(policy_session)), &[])
}

pub fn flush_cmd(handle: u32) -> Vec<u8> {
    command(CC_FLUSH_CONTEXT, &[], None, &handle.to_be_bytes())
}

/// TPM2B_NV_PUBLIC for an 8-byte counter at `index`.
pub fn nv_counter_public(index: u32) -> Vec<u8> {
    let mut t = Vec::with_capacity(14);
    put32(&mut t, index);
    put16(&mut t, ALG_SHA256);
    put32(&mut t, NV_COUNTER_ATTRS);
    put16(&mut t, 0); // authPolicy
    put16(&mut t, 8); // dataSize
    let mut b = Vec::with_capacity(16);
    put2b(&mut b, &t);
    b
}

pub fn nv_define_counter_cmd(index: u32) -> Vec<u8> {
    let mut p = Vec::with_capacity(18);
    put16(&mut p, 0); // auth (empty)
    p.extend_from_slice(&nv_counter_public(index));
    command(CC_NV_DEFINE_SPACE, &[RH_OWNER], Some(&auth_area(RS_PW)), &p)
}

pub fn nv_increment_cmd(index: u32) -> Vec<u8> {
    command(CC_NV_INCREMENT, &[index, index], Some(&auth_area(RS_PW)), &[])
}

pub fn nv_read_counter_cmd(index: u32) -> Vec<u8> {
    let mut p = Vec::with_capacity(4);
    put16(&mut p, 8); // size
    put16(&mut p, 0); // offset
    command(CC_NV_READ, &[index, index], Some(&auth_area(RS_PW)), &p)
}

// --- decoding ---------------------------------------------------------------------------

/// A parsed response: the handle (if the command returns one) and the parameter area.
#[derive(Debug, PartialEq, Eq)]
pub struct Response {
    pub handle: Option<u32>,
    pub params: Vec<u8>,
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        if self.b.len() - self.at < n {
            return Err(Error::Malformed("short"));
        }
        let s = &self.b[self.at..self.at + n];
        self.at += n;
        Ok(s)
    }
    fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    /// The bytes of a TPM2B (without its size).
    fn tpm2b(&mut self) -> Result<&'a [u8], Error> {
        let n = self.u16()? as usize;
        self.take(n)
    }
    /// A TPM2B with its size prefix, exactly as on the wire.
    fn tpm2b_raw(&mut self) -> Result<&'a [u8], Error> {
        let start = self.at;
        self.tpm2b()?;
        Ok(&self.b[start..self.at])
    }
}

/// Check the header and the response code; split off the handle and the parameters
/// (session-tagged responses carry a u32 parameterSize; the session area is dropped).
pub fn parse_response(r: &[u8], has_handle: bool) -> Result<Response, Error> {
    let mut rd = Reader { b: r, at: 0 };
    let tag = rd.u16()?;
    let size = rd.u32()? as usize;
    let rc = rd.u32()?;
    if size != r.len() {
        return Err(Error::Malformed("size field does not match"));
    }
    if rc != 0 {
        return Err(Error::Rc(rc));
    }
    let handle = if has_handle { Some(rd.u32()?) } else { None };
    let params = match tag {
        ST_SESSIONS => {
            let n = rd.u32()? as usize;
            rd.take(n)?.to_vec()
        }
        ST_NO_SESSIONS => r[rd.at..].to_vec(),
        _ => return Err(Error::Malformed("bad tag")),
    };
    Ok(Response { handle, params })
}

fn call(t: &mut dyn Transport, cmd: &[u8], has_handle: bool) -> Result<Response, Error> {
    let r = t.transact(cmd)?;
    parse_response(&r, has_handle)
}

// --- operations -------------------------------------------------------------------------

pub fn create_primary(t: &mut dyn Transport) -> Result<u32, Error> {
    call(t, &create_primary_cmd(), true)?.handle.ok_or(Error::Malformed("no handle"))
}

pub fn flush(t: &mut dyn Transport, handle: u32) {
    let _ = call(t, &flush_cmd(handle), false);
}

pub fn start_session(t: &mut dyn Transport, kind: u8, nonce: &[u8]) -> Result<u32, Error> {
    call(t, &start_auth_session_cmd(kind, nonce), true)?.handle.ok_or(Error::Malformed("no handle"))
}

pub fn policy_pcr(t: &mut dyn Transport, session: u32, pcrs: &[u32]) -> Result<(), Error> {
    call(t, &policy_pcr_cmd(session, pcrs), false).map(|_| ())
}

/// The policy digest of "PCR 7 as it is now", from a trial session.
pub fn trial_policy(t: &mut dyn Transport, nonce: &[u8]) -> Result<Vec<u8>, Error> {
    let s = start_session(t, SE_TRIAL, nonce)?;
    let r = policy_pcr(t, s, &[PCR]).and_then(|_| call(t, &policy_get_digest_cmd(s), false));
    flush(t, s);
    let p = r?.params;
    let mut rd = Reader { b: &p, at: 0 };
    let d = rd.tpm2b()?;
    if d.len() != 32 {
        return Err(Error::Malformed("policy digest is not 32 bytes"));
    }
    Ok(d.to_vec())
}

/// The PolicyPCR digest a fresh session reaches for `pcr_digest` = sha256 over the selected
/// PCR values (TPM 2.0 Part 3, 23.7): sha256(0^32 || TPM_CC_PolicyPCR || pcrs || pcr_digest).
pub fn expected_policy_pcr(pcrs: &[u32], pcr_digest: &[u8; 32]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update([0u8; 32]);
    h.update(CC_POLICY_PCR.to_be_bytes());
    h.update(pcr_selection(pcrs));
    h.update(pcr_digest);
    let mut out = [0u8; 32];
    out.copy_from_slice(&h.finalize());
    out
}

/// (private, public) TPM2B blobs of a new sealed object holding `data`.
pub fn create_sealed(t: &mut dyn Transport, parent: u32, policy: &[u8], data: &[u8]) -> Result<(Vec<u8>, Vec<u8>), Error> {
    let mut cmd = create_sealed_cmd(parent, policy, data);
    let r = t.transact(&cmd);
    cmd.fill(0);
    let p = parse_response(&r?, false)?.params;
    let mut rd = Reader { b: &p, at: 0 };
    let private = rd.tpm2b_raw()?.to_vec();
    let public = rd.tpm2b_raw()?.to_vec();
    Ok((private, public))
}

pub fn load(t: &mut dyn Transport, parent: u32, private: &[u8], public: &[u8]) -> Result<u32, Error> {
    call(t, &load_cmd(parent, private, public), true)?.handle.ok_or(Error::Malformed("no handle"))
}

/// Unseal with a satisfied policy session. The caller wipes the result.
pub fn unseal(t: &mut dyn Transport, item: u32, session: u32) -> Result<Vec<u8>, Error> {
    let mut r = t.transact(&unseal_cmd(item, session))?;
    let parsed = parse_response(&r, false);
    r.fill(0);
    let mut p = parsed?.params;
    let mut rd = Reader { b: &p, at: 0 };
    let out = rd.tpm2b().map(|d| d.to_vec());
    p.fill(0);
    out
}

/// Define the counter index; an index that already exists is fine.
pub fn nv_define_counter(t: &mut dyn Transport, index: u32) -> Result<(), Error> {
    match call(t, &nv_define_counter_cmd(index), false) {
        Ok(_) => Ok(()),
        Err(Error::Rc(rc)) if rc & 0xFFF == RC_NV_DEFINED => Ok(()),
        Err(e) => Err(e),
    }
}

pub fn nv_increment(t: &mut dyn Transport, index: u32) -> Result<(), Error> {
    call(t, &nv_increment_cmd(index), false).map(|_| ())
}

/// The counter value; `None` if it was never incremented.
pub fn nv_read_counter(t: &mut dyn Transport, index: u32) -> Result<Option<u64>, Error> {
    let r = match call(t, &nv_read_counter_cmd(index), false) {
        Ok(r) => r,
        Err(Error::Rc(rc)) if rc & 0xFFF == RC_NV_UNINITIALIZED => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut rd = Reader { b: &r.params, at: 0 };
    let d = rd.tpm2b()?;
    let v: [u8; 8] = d.try_into().map_err(|_| Error::Malformed("counter is not 8 bytes"))?;
    Ok(Some(u64::from_be_bytes(v)))
}

/// Rollback floor: how many times the counter moved since install. The updater (step 148)
/// refuses a version below it and increments the counter when it accepts a newer one.
pub fn rollback_floor(base: u64, now: u64) -> Option<u64> {
    if base == NO_COUNTER {
        return None;
    }
    now.checked_sub(base)
}

// --- the sealed blob on the ESP ---------------------------------------------------------

const BLOB_MAGIC: &[u8; 4] = b"ATP2";
const BLOB_VERSION: u16 = 1;
/// SRK template id stored in the blob: 1 = ECC P-256 (srk_public()).
pub const SRK_ECC_P256: u8 = 1;

/// `allternit/state.tpm2`: magic "ATP2", u16 version, u8 SRK template, u32 PCR mask,
/// u32 NV index (0 = none), then the TPM2B private and TPM2B public exactly as Create
/// returned them. Not secret; integrity comes from the TPM (Load fails on a changed blob).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blob {
    pub srk: u8,
    pub pcr_mask: u32,
    pub nv_index: u32,
    pub private: Vec<u8>,
    pub public: Vec<u8>,
}

impl Blob {
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(15 + self.private.len() + self.public.len());
        b.extend_from_slice(BLOB_MAGIC);
        put16(&mut b, BLOB_VERSION);
        b.push(self.srk);
        put32(&mut b, self.pcr_mask);
        put32(&mut b, self.nv_index);
        b.extend_from_slice(&self.private);
        b.extend_from_slice(&self.public);
        b
    }

    pub fn decode(b: &[u8]) -> Result<Blob, String> {
        let mut rd = Reader { b, at: 0 };
        let bad = |_| "state.tpm2 is truncated".to_string();
        if rd.take(4).map_err(bad)? != BLOB_MAGIC {
            return Err("state.tpm2 has no ATP2 magic".into());
        }
        let v = rd.u16().map_err(bad)?;
        if v != BLOB_VERSION {
            return Err(format!("state.tpm2 version {v}, want {BLOB_VERSION}"));
        }
        let srk = rd.take(1).map_err(bad)?[0];
        if srk != SRK_ECC_P256 {
            return Err(format!("state.tpm2 SRK template {srk} is unknown"));
        }
        let pcr_mask = rd.u32().map_err(bad)?;
        if pcr_mask != 1 << PCR {
            return Err(format!("state.tpm2 PCR mask 0x{pcr_mask:x}, want PCR {PCR}"));
        }
        let nv_index = rd.u32().map_err(bad)?;
        let private = rd.tpm2b_raw().map_err(bad)?.to_vec();
        let public = rd.tpm2b_raw().map_err(bad)?.to_vec();
        if rd.at != b.len() {
            return Err("state.tpm2 has trailing bytes".into());
        }
        if private.len() <= 2 || public.len() <= 2 {
            return Err("state.tpm2 has an empty object".into());
        }
        Ok(Blob { srk, pcr_mask, nv_index, private, public })
    }
}

/// Sealed payload: volume key || u64 BE counter base.
pub fn payload(key: &[u8], base: u64) -> Vec<u8> {
    let mut p = Vec::with_capacity(key.len() + 8);
    p.extend_from_slice(key);
    p.extend_from_slice(&base.to_be_bytes());
    p
}

/// Split an unsealed payload into (key, base) for a `key_len`-byte volume key.
pub fn split_payload(p: &[u8], key_len: usize) -> Result<(Vec<u8>, u64), String> {
    if p.len() != key_len + 8 {
        return Err(format!("unsealed {} bytes, want {}", p.len(), key_len + 8));
    }
    let base = u64::from_be_bytes(p[key_len..].try_into().unwrap());
    Ok((p[..key_len].to_vec(), base))
}

/// Installer: define/initialise the NV counter (best effort), seal key || base under the
/// current PCR 7 and return the blob. `nonce` is 32 fresh random bytes.
/// Returns the blob and whether the counter is in use.
pub fn seal_key(t: &mut dyn Transport, key: &[u8], nonce: &[u8]) -> Result<(Blob, bool), Error> {
    let base = nv_define_counter(t, NV_INDEX)
        .and_then(|_| nv_increment(t, NV_INDEX))
        .and_then(|_| nv_read_counter(t, NV_INDEX))
        .ok()
        .flatten();
    let policy = trial_policy(t, nonce)?;
    let srk = create_primary(t)?;
    let mut data = payload(key, base.unwrap_or(NO_COUNTER));
    let r = create_sealed(t, srk, &policy, &data);
    data.fill(0);
    flush(t, srk);
    let (private, public) = r?;
    let nv_index = if base.is_some() { NV_INDEX } else { 0 };
    Ok((Blob { srk: SRK_ECC_P256, pcr_mask: 1 << PCR, nv_index, private, public }, base.is_some()))
}

/// Init: recreate the SRK, load the blob, satisfy PolicyPCR(7), unseal.
/// Returns the payload (the caller wipes it). `Error::is_policy_fail` = PCR 7 changed.
pub fn unseal_blob(t: &mut dyn Transport, blob: &Blob, nonce: &[u8]) -> Result<Vec<u8>, Error> {
    let srk = create_primary(t)?;
    let item = load(t, srk, &blob.private, &blob.public);
    flush(t, srk);
    let item = item?;
    let out = start_session(t, SE_POLICY, nonce).and_then(|s| {
        let r = policy_pcr(t, s, &[PCR]).and_then(|_| unseal(t, item, s));
        // continueSession was clear, so a successful Unseal already ended the session.
        if r.is_err() {
            flush(t, s);
        }
        r
    });
    flush(t, item);
    out
}

// --- unlock decision --------------------------------------------------------------------

/// Where PID 1 may get the state key from, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Unseal the blob on the ESP with the TPM.
    Tpm,
    /// The TEST ONLY volume key in the initramfs (dev/CI images only).
    TestKey,
    /// Ask for the keyslot 0 passphrase on tty0 (3 tries).
    Recovery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnlockFacts {
    /// `allternit/state.tpm2` is on the ESP.
    pub blob: bool,
    /// `/dev/tpmrm0` exists.
    pub tpm: bool,
    /// The TEST ONLY key file is in the initramfs.
    pub test_key: bool,
    /// The initramfs carries the release marker (mkimage --release).
    pub release: bool,
}

/// TPM first when the disk was sealed; the TEST key only in a non-release image whose state
/// was never sealed; the recovery passphrase always last.
pub fn unlock_order(f: UnlockFacts) -> Vec<Source> {
    let mut v = Vec::with_capacity(2);
    if f.blob && f.tpm {
        v.push(Source::Tpm);
    }
    if !f.blob && f.test_key && !f.release {
        v.push(Source::TestKey);
    }
    v.push(Source::Recovery);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn pcr7_selection() {
        assert_eq!(hex(&pcr_selection(&[7])), "00000001000b03800000");
        assert_eq!(hex(&pcr_selection(&[0, 7, 8, 23])), "00000001000b03810180");
        assert_eq!(hex(&pcr_selection(&[24])), "00000001000b03000000", "out of range is ignored");
    }

    #[test]
    fn password_auth_area() {
        assert_eq!(hex(&auth_area(RS_PW)), "00000009400000090000000000");
    }

    #[test]
    fn create_primary_bytes() {
        let want = concat!(
            "8002", "00000043", "00000131", "40000001",
            "00000009", "40000009", "0000", "00", "0000",
            "0004", "0000", "0000",
            "001a", "0023", "000b", "00030472", "0000", "0006", "0080", "0043", "0010", "0003", "0010", "0000", "0000",
            "0000", "00000000"
        );
        assert_eq!(hex(&create_primary_cmd()), want);
        assert_eq!(SRK_ATTRS, 0x0003_0472);
    }

    #[test]
    fn session_and_policy_bytes() {
        let nonce = [0x11u8; 32];
        // 59 = 10 header + 8 handles + 34 nonce + 2 salt + 1 type + 2 symmetric + 2 authHash.
        assert_eq!(
            hex(&start_auth_session_cmd(SE_TRIAL, &nonce)),
            format!("80010000003b0000017640000007400000070020{}0000030010000b", hex(&nonce))
        );
        assert_eq!(hex(&policy_pcr_cmd(0x0300_0000, &[PCR])), "80010000001a0000017f03000000000000000001000b03800000");
        assert_eq!(hex(&policy_get_digest_cmd(0x0300_0000)), "80010000000e0000018903000000");
        assert_eq!(hex(&flush_cmd(0x8000_0001)), "80010000000e0000016580000001");
    }

    #[test]
    fn unseal_uses_the_policy_session() {
        assert_eq!(hex(&unseal_cmd(0x8000_0001, 0x0300_0000)), "80020000001b0000015e8000000100000009030000000000000000");
    }

    #[test]
    fn sealed_object_template() {
        let policy = [0xaau8; 32];
        let p = seal_public(&policy);
        let want = format!("002e0008000b00000412{}{}00100000", "0020", hex(&policy));
        assert_eq!(hex(&p), want);
        let c = create_sealed_cmd(0x8000_0000, &policy, &[1, 2, 3]);
        // inSensitive: 0007 { 0000, 0003 010203 }
        assert_eq!(hex(&c[27..36]), "000700000003010203");
        assert_eq!(hex(&c[..14]), format!("8002{:08x}0000015380000000", c.len()));
    }

    #[test]
    fn nv_counter_bytes() {
        assert_eq!(NV_COUNTER_ATTRS, 0x0206_0016);
        assert_eq!(hex(&nv_counter_public(NV_INDEX)), "000e013a7e01000b0206001600000008");
        assert_eq!(
            hex(&nv_define_counter_cmd(NV_INDEX)),
            "80020000002d0000012a40000001000000094000000900000000000000000e013a7e01000b0206001600000008"
        );
        assert_eq!(hex(&nv_increment_cmd(NV_INDEX)), "80020000001f00000134013a7e01013a7e0100000009400000090000000000");
        assert_eq!(hex(&nv_read_counter_cmd(NV_INDEX)), "8002000000230000014e013a7e01013a7e010000000940000009000000000000080000");
    }

    #[test]
    fn policy_pcr_reference_digest() {
        // python: sha256(0^32 || be32(0x17f) || sel || sha256(0^32)) for PCR 7 all zero.
        let mut pcr_digest = [0u8; 32];
        pcr_digest.copy_from_slice(&Sha256::digest([0u8; 32]));
        assert_eq!(
            hex(&expected_policy_pcr(&[PCR], &pcr_digest)),
            "8b5682d81b29435d08d79278150611dc7e5923b2fefcce684a09577b40130a8b"
        );
    }

    #[test]
    fn responses() {
        // CreatePrimary-style: sessions tag, handle, parameterSize, params, session area.
        let r = [
            0x80, 0x02, 0, 0, 0, 0x1a, 0, 0, 0, 0, 0x80, 0, 0, 0, 0, 0, 0, 3, 0xaa, 0xbb, 0xcc, 0, 0, 1, 0, 0,
        ];
        let p = parse_response(&r, true).unwrap();
        assert_eq!(p, Response { handle: Some(0x8000_0000), params: vec![0xaa, 0xbb, 0xcc] });
        // No-sessions response: everything after the header (and handle) is parameters.
        let r = [0x80, 0x01, 0, 0, 0, 0x0e, 0, 0, 0, 0, 0x03, 0, 0, 0];
        assert_eq!(parse_response(&r, true).unwrap().handle, Some(0x0300_0000));
        // Error codes and size checks.
        let r = [0x80, 0x01, 0, 0, 0, 0x0a, 0, 0, 0x09, 0x9d];
        let e = parse_response(&r, false).unwrap_err();
        assert_eq!(e, Error::Rc(0x99d));
        assert!(e.is_policy_fail());
        assert!(!Error::Rc(0x98e).is_policy_fail(), "auth fail is not a policy mismatch");
        assert!(!Error::Rc(0x14a).is_policy_fail());
        assert!(parse_response(&[0x80, 0x01, 0, 0, 0, 0x0b, 0, 0, 0, 0], false).is_err());
    }

    /// Replays canned responses and records the commands.
    struct Fake {
        replies: Vec<Vec<u8>>,
        sent: Vec<u32>,
    }

    impl Transport for Fake {
        fn transact(&mut self, cmd: &[u8]) -> Result<Vec<u8>, Error> {
            self.sent.push(u32::from_be_bytes(cmd[6..10].try_into().unwrap()));
            if self.replies.is_empty() {
                return Err(Error::Io("no reply".into()));
            }
            Ok(self.replies.remove(0))
        }
    }

    fn ok(tag: u16, handle: Option<u32>, params: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        put16(&mut b, tag);
        put32(&mut b, 0);
        put32(&mut b, 0);
        if let Some(h) = handle {
            put32(&mut b, h);
        }
        if tag == ST_SESSIONS {
            put32(&mut b, params.len() as u32);
            b.extend_from_slice(params);
            b.extend_from_slice(&[0, 0, 1, 0, 0]);
        } else {
            b.extend_from_slice(params);
        }
        let n = b.len() as u32;
        b[2..6].copy_from_slice(&n.to_be_bytes());
        b
    }

    fn rc(code: u32) -> Vec<u8> {
        let mut b = vec![0x80, 0x01, 0, 0, 0, 10];
        put32(&mut b, code);
        b
    }

    #[test]
    fn unseal_flow_and_policy_mismatch() {
        let blob = Blob { srk: SRK_ECC_P256, pcr_mask: 1 << 7, nv_index: NV_INDEX, private: vec![0, 1, 9], public: vec![0, 1, 8] };
        let mut sealed = Vec::new();
        put2b(&mut sealed, &payload(&[0x5a; 64], 41));
        let mut t = Fake {
            replies: vec![
                ok(ST_SESSIONS, Some(0x8000_0000), &[0, 0]), // CreatePrimary (params trimmed)
                ok(ST_SESSIONS, Some(0x8000_0001), &[0, 0]), // Load
                ok(ST_NO_SESSIONS, None, &[]),               // Flush SRK
                ok(ST_NO_SESSIONS, Some(0x0300_0000), &[0, 0]), // StartAuthSession
                ok(ST_NO_SESSIONS, None, &[]),               // PolicyPCR
                ok(ST_SESSIONS, None, &sealed),              // Unseal
                ok(ST_NO_SESSIONS, None, &[]),               // Flush item
            ],
            sent: vec![],
        };
        let out = unseal_blob(&mut t, &blob, &[7; 32]).unwrap();
        assert_eq!(split_payload(&out, 64).unwrap(), (vec![0x5a; 64], 41));
        assert_eq!(
            t.sent,
            [CC_CREATE_PRIMARY, CC_LOAD, CC_FLUSH_CONTEXT, CC_START_AUTH_SESSION, CC_POLICY_PCR, CC_UNSEAL, CC_FLUSH_CONTEXT]
        );

        let mut t = Fake {
            replies: vec![
                ok(ST_SESSIONS, Some(0x8000_0000), &[0, 0]),
                ok(ST_SESSIONS, Some(0x8000_0001), &[0, 0]),
                ok(ST_NO_SESSIONS, None, &[]),
                ok(ST_NO_SESSIONS, Some(0x0300_0000), &[0, 0]),
                ok(ST_NO_SESSIONS, None, &[]),
                rc(0x99d), // Unseal: policy fail on session 1
                ok(ST_NO_SESSIONS, None, &[]),
                ok(ST_NO_SESSIONS, None, &[]),
            ],
            sent: vec![],
        };
        assert!(unseal_blob(&mut t, &blob, &[7; 32]).unwrap_err().is_policy_fail());
    }

    #[test]
    fn blob_round_trip() {
        let b = Blob { srk: SRK_ECC_P256, pcr_mask: 0x80, nv_index: NV_INDEX, private: vec![0, 2, 1, 2], public: vec![0, 3, 4, 5, 6] };
        let e = b.encode();
        assert_eq!(hex(&e[..15]), "4154503200010100000080013a7e01");
        assert_eq!(Blob::decode(&e).unwrap(), b);
        assert!(Blob::decode(&e[..e.len() - 1]).is_err());
        let mut x = e.clone();
        x.push(0);
        assert!(Blob::decode(&x).is_err());
        let mut x = e.clone();
        x[10] = 0x01; // PCR mask 0x00000001 (PCR 0, not 7)
        assert!(Blob::decode(&x).is_err());
        assert!(split_payload(&[0; 71], 64).is_err());
        assert_eq!(rollback_floor(41, 44), Some(3));
        assert_eq!(rollback_floor(NO_COUNTER, 44), None);
        assert_eq!(rollback_floor(41, 40), None);
    }

    #[test]
    fn unlock_decision_order() {
        let f = |blob, tpm, test_key, release| unlock_order(UnlockFacts { blob, tpm, test_key, release });
        use Source::*;
        assert_eq!(f(true, true, false, true), [Tpm, Recovery]);
        assert_eq!(f(true, true, true, false), [Tpm, Recovery], "a sealed disk never falls to the TEST key");
        assert_eq!(f(true, false, true, false), [Recovery], "sealed but no TPM: passphrase only");
        assert_eq!(f(false, true, true, false), [TestKey, Recovery], "dev image: TEST key first");
        assert_eq!(f(false, false, true, true), [Recovery], "release image: never the TEST key");
        assert_eq!(f(false, false, false, false), [Recovery]);
    }
}
