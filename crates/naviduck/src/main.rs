#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    match naviduck::cli::parse_cli_args(std::env::args()) {
        naviduck::cli::CliParseResult::RunGui => naviduck::run(),
        naviduck::cli::CliParseResult::RunJob(args) => {
            let code = naviduck::cli::run_job_cli(args);
            std::process::exit(code);
        }
        naviduck::cli::CliParseResult::Error(msg) => {
            eprintln!("{msg}");
            std::process::exit(2);
        }
    }
}
