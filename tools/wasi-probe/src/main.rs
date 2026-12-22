use std::env;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

fn main() {
    println!("Hello from VEYXON WASI probe!");

    let a: i32 = 21;
    let b: i32 = 2;
    let prod: i32 = a * b;
    let msg = format!("Arithmetic: {a} * {b} = {prod}");
    println!("{msg}");

    let args: Vec<String> = env::args().collect();
    println!("Args({}): {:?}", args.len(), args);

    match env::var("VEYXON_PROBE_ENV") {
        Ok(val) => println!("Env(VEYXON_PROBE_ENV)={val}"),
        Err(_) => println!("Env(VEYXON_PROBE_ENV)=<unset>"),
    }

    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => println!("ClockUnixSecs={:.3}", d.as_secs_f64()),
        Err(e) => println!("ClockErr={e}"),
    }

    let mut i = 1;
    while i < args.len() {
        if args[i] == "--probe-fs" {
            if let Some(path) = args.get(i + 1) {
                match fs::read_to_string(path) {
                    Ok(content) => println!("FS_OK({path})={}", content.trim()),
                    Err(err) => println!("FS_ERR({path})={:?}: {err}", err.kind()),
                }
                i += 2;
                continue;
            }
        }
        i += 1;
    }
}
