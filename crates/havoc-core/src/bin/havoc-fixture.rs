fn main() -> std::process::ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("success") => {
            println!("Fixture completed.");
            eprintln!("Fixture diagnostic.");
            std::process::ExitCode::SUCCESS
        }
        Some("failure") => {
            eprintln!("Fixture exited with code 7.");
            std::process::ExitCode::from(7)
        }
        _ => std::process::ExitCode::from(2),
    }
}
