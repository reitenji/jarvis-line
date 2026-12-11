use std::{
    env, fs,
    io::{self, Read},
    process,
};

fn main() {
    let mut record = env::args()
        .skip(1)
        .collect::<Vec<_>>()
        .join("\n")
        .into_bytes();
    record.extend_from_slice(b"\n\n");
    io::stdin().read_to_end(&mut record).unwrap();
    let bin = env::current_exe().unwrap();
    fs::write(bin.with_extension("receipt"), record).unwrap();
    println!("fixture stdout");
    eprintln!("fixture stderr");
    process::exit(37);
}
