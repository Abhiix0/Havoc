use std::{
    io::{self, Write},
    process::{Command, ExitCode},
    thread,
    time::Duration,
};

fn main() -> ExitCode {
    use havoc_core::baseline::{Scenario, dispatch_fixture, start_fixture};
    if let Some(exit) = dispatch_fixture() {
        return exit;
    }
    if std::env::args().nth(1).as_deref() == Some("--baseline-probe") {
        let input = std::env::args().nth(2).unwrap();
        let scenario = Scenario::ALL
            .into_iter()
            .find(|scenario| scenario.key() == input)
            .unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let report = runtime.block_on(async {
            start_fixture(havoc_core::execution::RunId(1), scenario)
                .unwrap()
                .wait()
                .await
        });
        println!("{}", serde_json::to_string(&report).unwrap());
        return ExitCode::SUCCESS;
    }
    match std::env::args().nth(1).as_deref() {
        Some("success") => {
            println!("Fixture completed.");
            eprintln!("Fixture diagnostic.");
        }
        Some("failure") => {
            eprintln!("Fixture exited with code 7.");
            return ExitCode::from(7);
        }
        Some("sleep") => {
            println!("Waiting.");
            thread::sleep(Duration::from_secs(6));
        }
        Some("volume") => {
            let diagnostics = thread::spawn(|| fill(io::stderr().lock(), b'e'));
            fill(io::stdout().lock(), b'o');
            diagnostics.join().unwrap();
        }
        Some("invalid-utf8") => io::stdout().write_all(b"valid\xfftail").unwrap(),
        Some("args") => {
            for value in std::env::args().skip(2) {
                println!("{value:?}");
            }
            println!(
                "Test marker set: {}",
                std::env::var("HAVOC_TEST_MARKER").as_deref() == Ok("explicit")
            );
            println!("Inherited PATH set: {}", std::env::var_os("PATH").is_some());
        }
        Some("descendant") => {
            let mut child = Command::new(std::env::current_exe().unwrap())
                .arg("sleep")
                .spawn()
                .unwrap();
            println!("child pid: {}", child.id());
            // The test deliberately leaves ownership and termination to the supervisor.
            let _ = child.try_wait();
            thread::sleep(Duration::from_secs(6));
        }
        _ => return ExitCode::from(2),
    }
    ExitCode::SUCCESS
}

fn fill(mut writer: impl Write, byte: u8) {
    for _ in 0..256 {
        writer.write_all(&[byte; 4096]).unwrap();
    }
}
