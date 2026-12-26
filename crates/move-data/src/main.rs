use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: move-data --from /path/old.db [--check]

Copies every record from the old SQLite file to the Postgres in SB_DATABASE_URL and compares both sides.
The old file is only read. Postgres gets everything or nothing, and nothing there is overwritten or deleted.
  --from   the old SQLite file
  --check  only compare";

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let (from, check) = match arguments(std::env::args_os().skip(1)) {
        Ok(Some(arguments)) => arguments,
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(problem) => {
            eprintln!("{problem}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let Some(address) = std::env::var("SB_DATABASE_URL").ok().filter(|address| !address.trim().is_empty()) else {
        eprintln!("SB_DATABASE_URL is not set");
        return ExitCode::from(2);
    };
    let started = std::time::Instant::now();
    let megabytes = std::fs::metadata(&from).map_or(0.0, |file| file.len() as f64 / 1_000_000.0);
    match silicon_browser_move_data::run(&from, address.trim(), check).await {
        Ok(tables) => {
            let width = tables.iter().map(|table| table.name.len()).max().unwrap_or_default();
            for table in &tables {
                println!("{:width$}  {:>10} rows  sha256 {}", table.name, table.rows, table.sha256);
            }
            let rows: u64 = tables.iter().map(|table| table.rows).sum();
            let seconds = started.elapsed().as_secs_f64();
            println!("{} tables with {rows} rows, both sides are equal.", tables.len());
            println!("The old file has {megabytes:.1} MB. This took {seconds:.1} seconds.");
            ExitCode::SUCCESS
        }
        Err(problem) => {
            eprintln!("Stopped: {problem}");
            ExitCode::FAILURE
        }
    }
}

fn arguments(mut given: impl Iterator<Item = std::ffi::OsString>) -> Result<Option<(PathBuf, bool)>, String> {
    let (mut from, mut check) = (None, false);
    while let Some(argument) = given.next() {
        match argument.to_str() {
            Some("--from") if from.is_none() => {
                from = Some(PathBuf::from(given.next().ok_or("--from needs a path")?));
            }
            Some("--check") => check = true,
            Some("--help" | "-h") => return Ok(None),
            // Not repeated here: somebody may have typed the Postgres address, with its password.
            _ => return Err("there is an argument that move-data does not know".into()),
        }
    }
    Ok(Some((from.ok_or("--from is missing")?, check)))
}
