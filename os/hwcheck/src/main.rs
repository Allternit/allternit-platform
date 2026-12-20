//! One-shot hardware probe. Prints the `hw:` report lines to stdout and always exits 0.
//! Usage: hwcheck [--root DIR]   (DIR defaults to `/`; tests point it at a fake tree).

use std::path::PathBuf;

fn main() {
    let mut root = PathBuf::from("/");
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--root" {
            if let Some(v) = args.next() {
                root = PathBuf::from(v);
            }
        } else if let Some(v) = a.strip_prefix("--root=") {
            root = PathBuf::from(v);
        }
    }
    for line in allternit_hwcheck::report(&root) {
        println!("{line}");
    }
}
