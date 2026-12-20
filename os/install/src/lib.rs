//! AllternitOS installer library (plan step 142): pure logic (target filter, boot-disk
//! refusal, GPT layout and bytes, boot state, LUKS2 header, admission). No syscalls here, so
//! the tests run on any host; the binary (`main.rs`) does the disk I/O on Linux.

pub mod disk;
