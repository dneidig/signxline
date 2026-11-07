//! `pades seal <in.pdf> <out.pdf> <ca.pem> [placeholder_bytes]`
//!
//! Generates a fresh test CA and seal key, seals `in.pdf` into `out.pdf` and
//! writes the CA certificate to `ca.pem` for the validator's trust root.

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 5 || args[1] != "seal" {
        eprintln!("usage: pades seal <in.pdf> <out.pdf> <ca.pem> [placeholder_bytes]");
        std::process::exit(2);
    }
    let placeholder = args.get(5).map(|s| s.parse().expect("placeholder_bytes")).unwrap_or(16384);
    let input = std::fs::read(&args[2]).expect("read input");
    let (ca_pem, key) = pades::test_ca_and_seal_key();
    match pades::seal(&input, &key, placeholder) {
        Ok(out) => {
            std::fs::write(&args[3], out).expect("write output");
            std::fs::write(&args[4], ca_pem).expect("write CA");
            eprintln!("sealed {} -> {} (CA: {})", args[2], args[3], args[4]);
        }
        Err(e) => {
            eprintln!("seal failed: {e}");
            std::process::exit(1);
        }
    }
}
