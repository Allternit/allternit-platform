//! AllternitOS PID 1 library: pure logic (config parsing, service ordering,
//! restart policy, dm-verity, A/B slot state, LUKS2 header, signed manifest, Secure Boot
//! variable, TPM2 command encoding). No syscalls here (the TPM transport is a plain file), so
//! the tests run on any host.

pub mod cmdline;
pub mod config;
pub mod control;
pub mod events;
pub mod luks;
pub mod manifest;
pub mod power;
pub mod secureboot;
pub mod slot;
pub mod tpm;
pub mod verity;
